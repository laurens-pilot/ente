use std::io::{self, Read};

use chacha20::{
    ChaCha20,
    cipher::{KeyIvInit, StreamCipher, consts::U10, generic_array::GenericArray},
    hchacha,
};
use poly1305::{
    Poly1305,
    universal_hash::{KeyInit, UniversalHash},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use super::DECRYPTION_CHUNK_SIZE;
use crate::crypto::{Error, Header, Key, Result};

const MAC_BYTES: usize = 16;
const BLOCK_BYTES: usize = 64;
const COUNTER_BYTES: usize = 4;
const TAG_REKEY: u8 = 0x02;
const TAG_FINAL: u8 = 0x03;
const INPUT_BYTES: usize = 16 * 1024;

struct UnverifiedReader<R> {
    reader: R,
    key: Zeroizing<[u8; 32]>,
    nonce: [u8; 12],
    chunk: Option<Chunk>,
    input: Box<[u8]>,
    start: usize,
    end: usize,
    eof: bool,
    finished: bool,
}

struct Chunk {
    cipher: ChaCha20,
    mac: Mac,
    tag: u8,
    body_len: usize,
}

struct Mac {
    poly: Poly1305,
    partial: [u8; MAC_BYTES],
    partial_len: usize,
}

impl Mac {
    fn new(key: &[u8]) -> Self {
        Self {
            poly: Poly1305::new(GenericArray::from_slice(key)),
            partial: [0; MAC_BYTES],
            partial_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        if self.partial_len > 0 {
            let count = data.len().min(MAC_BYTES - self.partial_len);
            self.partial[self.partial_len..self.partial_len + count]
                .copy_from_slice(&data[..count]);
            self.partial_len += count;
            data = &data[count..];
            if self.partial_len < MAC_BYTES {
                return;
            }
            self.poly.update_padded(&self.partial);
            self.partial_len = 0;
        }
        let whole = data.len() - data.len() % MAC_BYTES;
        self.poly.update_padded(&data[..whole]);
        let rest = &data[whole..];
        self.partial[..rest.len()].copy_from_slice(rest);
        self.partial_len = rest.len();
    }

    fn matches(self, expected: &[u8]) -> bool {
        let computed = self
            .poly
            .compute_unpadded(&self.partial[..self.partial_len]);
        computed.as_slice().ct_eq(expected).into()
    }
}

pub fn with_unverified_plaintext<R: Read, V, E: From<Error>>(
    header: &Header,
    key: &Key,
    ciphertext: R,
    consume: impl FnOnce(&mut dyn Read) -> std::result::Result<V, E>,
) -> std::result::Result<V, E> {
    let mut plaintext = UnverifiedReader::new(header, key, ciphertext);
    let value = consume(&mut plaintext)?;
    plaintext.finish()?;
    Ok(value)
}

impl<R: Read> UnverifiedReader<R> {
    fn new(header: &Header, key: &Key, reader: R) -> Self {
        let header = header.as_bytes();
        let subkey = hchacha::<U10>(
            GenericArray::from_slice(key.as_bytes()),
            GenericArray::from_slice(&header[..16]),
        );
        let mut nonce = [0; 12];
        nonce[0] = 1;
        nonce[COUNTER_BYTES..].copy_from_slice(&header[16..]);
        Self {
            reader,
            key: Zeroizing::new(subkey.into()),
            nonce,
            chunk: None,
            input: vec![0; INPUT_BYTES].into_boxed_slice(),
            start: 0,
            end: 0,
            eof: false,
            finished: false,
        }
    }

    fn finish(mut self) -> Result<()> {
        self.advance(None).map(drop)
    }

    fn advance(&mut self, mut out: Option<&mut [u8]>) -> Result<usize> {
        loop {
            if self.finished {
                self.ensure_exhausted()?;
                return Ok(0);
            }
            let buffered = self.end - self.start;
            let Some(chunk) = &mut self.chunk else {
                if buffered > 0 {
                    self.begin_chunk();
                } else if self.eof {
                    return Err(Error::StreamTruncated);
                } else {
                    self.fill()?;
                }
                continue;
            };
            let chunk_left = DECRYPTION_CHUNK_SIZE - 1 - chunk.body_len;
            let body_ready = if buffered >= chunk_left {
                chunk_left - MAC_BYTES
            } else {
                buffered.saturating_sub(MAC_BYTES)
            };
            if body_ready > 0 {
                let ciphertext = &self.input[self.start..self.start + body_ready];
                let count = match out.as_deref_mut() {
                    Some(out) => {
                        let count = body_ready.min(out.len());
                        let plaintext = &mut out[..count];
                        plaintext.copy_from_slice(&ciphertext[..count]);
                        chunk.cipher.apply_keystream(plaintext);
                        count
                    }
                    None => body_ready,
                };
                chunk.mac.update(&ciphertext[..count]);
                chunk.body_len += count;
                self.start += count;
                if out.is_some() {
                    return Ok(count);
                }
            } else if buffered >= chunk_left || (self.eof && buffered == MAC_BYTES) {
                self.end_chunk()?;
            } else if self.eof {
                return Err(Error::StreamPullFailed);
            } else {
                self.fill()?;
            }
        }
    }

    fn begin_chunk(&mut self) {
        let first = self.input[self.start];
        self.start += 1;
        let mut cipher = ChaCha20::new(
            GenericArray::from_slice(self.key.as_slice()),
            GenericArray::from_slice(&self.nonce),
        );
        let mut block = Zeroizing::new([0; BLOCK_BYTES]);
        cipher.apply_keystream(block.as_mut_slice());
        let mut mac = Mac::new(&block[..32]);
        let mut tag_block = [0; BLOCK_BYTES];
        tag_block[0] = first;
        cipher.apply_keystream(&mut tag_block);
        let tag = tag_block[0];
        tag_block[0] = first;
        mac.update(&tag_block);
        self.chunk = Some(Chunk {
            cipher,
            mac,
            tag,
            body_len: 0,
        });
    }

    fn end_chunk(&mut self) -> Result<()> {
        let Some(Chunk {
            mut mac,
            tag,
            body_len,
            ..
        }) = self.chunk.take()
        else {
            return Err(Error::StreamPullFailed);
        };
        mac.update(&[0; MAC_BYTES][..body_len % MAC_BYTES]);
        mac.update(&0u64.to_le_bytes());
        mac.update(&((BLOCK_BYTES + body_len) as u64).to_le_bytes());
        let stored = &self.input[self.start..self.start + MAC_BYTES];
        if !mac.matches(stored) {
            return Err(Error::StreamPullFailed);
        }
        for (nonce, mac) in self.nonce[COUNTER_BYTES..].iter_mut().zip(stored) {
            *nonce ^= mac;
        }
        self.start += MAC_BYTES;
        let counter =
            u32::from_le_bytes([self.nonce[0], self.nonce[1], self.nonce[2], self.nonce[3]])
                .wrapping_add(1);
        self.nonce[..COUNTER_BYTES].copy_from_slice(&counter.to_le_bytes());
        if tag & TAG_REKEY != 0 || counter == 0 {
            self.rekey();
        }
        self.finished = tag == TAG_FINAL;
        Ok(())
    }

    fn rekey(&mut self) {
        let mut next = Zeroizing::new([0; 40]);
        next[..32].copy_from_slice(self.key.as_slice());
        next[32..].copy_from_slice(&self.nonce[COUNTER_BYTES..]);
        ChaCha20::new(
            GenericArray::from_slice(self.key.as_slice()),
            GenericArray::from_slice(&self.nonce),
        )
        .apply_keystream(next.as_mut_slice());
        self.key.copy_from_slice(&next[..32]);
        self.nonce[COUNTER_BYTES..].copy_from_slice(&next[32..]);
        self.nonce[..COUNTER_BYTES].copy_from_slice(&1u32.to_le_bytes());
    }

    fn fill(&mut self) -> Result<()> {
        self.input.copy_within(self.start..self.end, 0);
        self.end -= self.start;
        self.start = 0;
        loop {
            match self.reader.read(&mut self.input[self.end..]) {
                Ok(0) => self.eof = true,
                Ok(count) => self.end += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
    }

    fn ensure_exhausted(&mut self) -> Result<()> {
        if self.end > self.start {
            return Err(Error::StreamTrailingData);
        }
        if !self.eof {
            self.start = 0;
            self.end = 0;
            self.fill()?;
            if self.end > 0 {
                return Err(Error::StreamTrailingData);
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for UnverifiedReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.advance(Some(out)).map_err(|error| match error {
            Error::Io(error) => error,
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::stream::{DECRYPTION_CHUNK_SIZE, ENCRYPTION_CHUNK_SIZE, encrypt_file};

    fn encrypted(length: usize) -> (Vec<u8>, Vec<u8>, Header, Key) {
        let key = Key::generate();
        let plaintext: Vec<u8> = (0..length).map(|i| (i * 31 % 251) as u8).collect();
        let mut ciphertext = Vec::new();
        let header = encrypt_file(&mut &plaintext[..], &mut ciphertext, &key).unwrap();
        (plaintext, ciphertext, header, key)
    }

    fn decrypt(ciphertext: &[u8], header: &Header, key: &Key, read_size: usize) -> Result<Vec<u8>> {
        let mut reader = UnverifiedReader::new(header, key, ciphertext);
        let mut plaintext = Vec::new();
        let mut buffer = vec![0; read_size];
        loop {
            match reader.read(&mut buffer)? {
                0 => break,
                count => plaintext.extend_from_slice(&buffer[..count]),
            }
        }
        reader.finish()?;
        Ok(plaintext)
    }

    struct Trickle<'a>(&'a [u8], usize);

    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let count = out.len().min(self.1).min(self.0.len());
            out[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    #[test]
    fn matches_the_chunked_decryptor_for_every_length() {
        for length in [
            0,
            1,
            15,
            16,
            17,
            100,
            1001,
            ENCRYPTION_CHUNK_SIZE - 1,
            ENCRYPTION_CHUNK_SIZE,
            ENCRYPTION_CHUNK_SIZE + 1,
            2 * ENCRYPTION_CHUNK_SIZE + 12_345,
        ] {
            let (plaintext, ciphertext, header, key) = encrypted(length);
            for read_size in [1, 7, 4096, 1 << 20] {
                if read_size < 4096 && length > 1 << 16 {
                    continue;
                }
                assert_eq!(
                    decrypt(&ciphertext, &header, &key, read_size).unwrap(),
                    plaintext,
                    "{length} bytes read {read_size} at a time"
                );
            }
        }
    }

    #[test]
    fn accepts_arbitrary_input_boundaries() {
        let (plaintext, ciphertext, header, key) = encrypted(ENCRYPTION_CHUNK_SIZE + 777);
        for step in [1, 13, 4093] {
            let mut reader = UnverifiedReader::new(&header, &key, Trickle(&ciphertext, step));
            let mut decrypted = Vec::new();
            reader.read_to_end(&mut decrypted).unwrap();
            reader.finish().unwrap();
            assert_eq!(decrypted, plaintext);
        }
    }

    #[test]
    fn rejects_tampering_in_any_chunk() {
        let (_, ciphertext, header, key) = encrypted(2 * ENCRYPTION_CHUNK_SIZE + 4321);
        let last = ciphertext.len() - 1;
        for position in [
            0,
            1,
            ENCRYPTION_CHUNK_SIZE / 2,
            DECRYPTION_CHUNK_SIZE - 1,
            DECRYPTION_CHUNK_SIZE,
            DECRYPTION_CHUNK_SIZE + 99,
            2 * DECRYPTION_CHUNK_SIZE - 5,
            2 * DECRYPTION_CHUNK_SIZE,
            2 * DECRYPTION_CHUNK_SIZE + 100,
            last,
        ] {
            let mut tampered = ciphertext.clone();
            tampered[position] ^= 0x01;
            assert!(
                decrypt(&tampered, &header, &key, 4096).is_err(),
                "tampering at {position} went unnoticed"
            );
            let reader = UnverifiedReader::new(&header, &key, &tampered[..]);
            assert!(
                reader.finish().is_err(),
                "finish missed tampering at {position}"
            );
        }
    }

    #[test]
    fn reports_tampering_by_the_end_of_the_tampered_chunk() {
        let (_, mut ciphertext, header, key) = encrypted(2 * ENCRYPTION_CHUNK_SIZE);
        ciphertext[10] ^= 0x80;
        let mut reader = UnverifiedReader::new(&header, &key, &ciphertext[..]);
        let mut released = 0;
        let mut buffer = vec![0; 4096];
        let error = loop {
            match reader.read(&mut buffer) {
                Ok(count) => released += count,
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(released <= ENCRYPTION_CHUNK_SIZE);
    }

    #[test]
    fn rejects_truncation_trailing_data_and_wrong_keys() {
        let (_, ciphertext, header, key) = encrypted(ENCRYPTION_CHUNK_SIZE + 50);
        assert!(matches!(
            UnverifiedReader::new(&header, &key, &ciphertext[..DECRYPTION_CHUNK_SIZE]).finish(),
            Err(Error::StreamTruncated)
        ));
        assert!(
            UnverifiedReader::new(&header, &key, &ciphertext[..ciphertext.len() - 1])
                .finish()
                .is_err()
        );
        assert!(matches!(
            UnverifiedReader::new(&header, &key, &ciphertext[..DECRYPTION_CHUNK_SIZE + 10])
                .finish(),
            Err(Error::StreamPullFailed)
        ));
        let mut trailing = ciphertext.clone();
        trailing.push(0);
        assert!(
            UnverifiedReader::new(&header, &key, &trailing[..])
                .finish()
                .is_err()
        );
        let (_, mut exact, exact_header, exact_key) = encrypted(ENCRYPTION_CHUNK_SIZE);
        exact.push(0);
        assert!(matches!(
            UnverifiedReader::new(&exact_header, &exact_key, &exact[..]).finish(),
            Err(Error::StreamTrailingData)
        ));
        assert!(matches!(
            UnverifiedReader::new(&header, &key, &[][..]).finish(),
            Err(Error::StreamTruncated)
        ));
        assert!(
            UnverifiedReader::new(&header, &Key::generate(), &ciphertext[..])
                .finish()
                .is_err()
        );
        UnverifiedReader::new(&header, &key, &ciphertext[..])
            .finish()
            .unwrap();
    }

    #[test]
    fn hands_back_the_value_only_once_every_chunk_verifies() {
        let (plaintext, ciphertext, header, key) = encrypted(2 * ENCRYPTION_CHUNK_SIZE + 100);
        let head = |reader: &mut dyn Read| -> Result<Vec<u8>> {
            let mut head = vec![0; 16];
            reader.read_exact(&mut head)?;
            Ok(head)
        };
        assert_eq!(
            with_unverified_plaintext(&header, &key, &ciphertext[..], head).unwrap(),
            plaintext[..16]
        );
        for position in [DECRYPTION_CHUNK_SIZE + 5, ciphertext.len() - 1] {
            let mut tampered = ciphertext.clone();
            tampered[position] ^= 0x01;
            assert!(
                with_unverified_plaintext(&header, &key, &tampered[..], head).is_err(),
                "tampering at {position} went unnoticed"
            );
        }
        let mut trailing = ciphertext.clone();
        trailing.push(0);
        assert!(with_unverified_plaintext(&header, &key, &trailing[..], head).is_err());
        assert!(
            with_unverified_plaintext(&header, &key, &ciphertext[..ciphertext.len() - 1], head)
                .is_err()
        );
    }

    #[test]
    fn requires_full_size_chunks_before_the_last() {
        let key = Key::generate();
        let mut encryptor = crate::crypto::stream::Encryptor::new(&key);
        let header = *encryptor.header();
        let mut ciphertext = encryptor.push(b"short", false).unwrap();
        ciphertext.extend(encryptor.push(b"final", true).unwrap());
        assert!(decrypt(&ciphertext, &header, &key, 64).is_err());
    }

    #[test]
    fn follows_rekey_and_push_tags_like_libsodium() {
        use crypto_secretstream::{Key as UpstreamKey, PushStream, Tag};
        let key = Key::generate();
        let (header, mut stream) =
            PushStream::init(rand_core_06::OsRng, &UpstreamKey::from(*key.as_bytes()));
        let header = Header::from_bytes(*header.as_ref());
        let mut ciphertext = Vec::new();
        let mut expected = Vec::new();
        for (index, tag) in [Tag::Rekey, Tag::Push, Tag::Message, Tag::Final]
            .into_iter()
            .enumerate()
        {
            let length = if index == 3 {
                999
            } else {
                ENCRYPTION_CHUNK_SIZE
            };
            let mut part = vec![index as u8 + 1; length];
            expected.extend_from_slice(&part);
            stream.push(&mut part, &[], tag).unwrap();
            ciphertext.extend_from_slice(&part);
        }
        assert_eq!(
            decrypt(&ciphertext, &header, &key, 1 << 16).unwrap(),
            expected
        );
    }
}
