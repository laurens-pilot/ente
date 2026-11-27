use crate::controller::PlatformError;

pub const SECTOR_BYTES: usize = 4096;
pub const HEADER_BYTES: usize = 20;

const MAGIC: [u8; 4] = *b"EFR1";
const SLOTS: usize = 2;
const CRC_POLYNOMIAL: u32 = 0xEDB8_8320;

pub trait Flash {
    fn capacity(&self) -> usize;
    fn read(&mut self, offset: usize, buffer: &mut [u8]) -> Result<(), PlatformError>;
    fn erase(&mut self, offset: usize, length: usize) -> Result<(), PlatformError>;
    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), PlatformError>;
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Flash(#[from] PlatformError),
    #[error("a record of {length} bytes exceeds the {limit}-byte slot")]
    TooLarge { length: usize, limit: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Header {
    sequence: u32,
    length: usize,
    checksum: u32,
}

impl Header {
    fn encode(&self) -> [u8; HEADER_BYTES] {
        let mut bytes = [0; HEADER_BYTES];
        bytes[..4].copy_from_slice(&MAGIC);
        bytes[4..8].copy_from_slice(&self.sequence.to_le_bytes());
        bytes[8..12].copy_from_slice(&(self.length as u32).to_le_bytes());
        bytes[12..16].copy_from_slice(&self.checksum.to_le_bytes());
        let own = crc32(&bytes[..16]);
        bytes[16..].copy_from_slice(&own.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8; HEADER_BYTES], limit: usize) -> Option<Self> {
        let word = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        if bytes[..4] != MAGIC || word(16) != crc32(&bytes[..16]) {
            return None;
        }
        let length = usize::try_from(word(8))
            .ok()
            .filter(|&length| length <= limit)?;
        Some(Self {
            sequence: word(4),
            length,
            checksum: word(12),
        })
    }
}

pub struct Records<F> {
    flash: F,
    slot_bytes: usize,
    newest: Option<(usize, u32)>,
}

impl<F: Flash> Records<F> {
    pub fn new(flash: F) -> Self {
        let slot_bytes = flash.capacity() / SLOTS / SECTOR_BYTES * SECTOR_BYTES;
        Self {
            flash,
            slot_bytes,
            newest: None,
        }
    }

    pub fn max_payload(&self) -> usize {
        self.slot_bytes.saturating_sub(HEADER_BYTES)
    }

    pub fn load(&mut self) -> Result<Option<Vec<u8>>, PlatformError> {
        let mut headers = self.headers()?;
        headers.sort_by_key(|(_, header)| std::cmp::Reverse(header.sequence));
        for (slot, header) in headers {
            let mut payload = vec![0; header.length];
            self.flash
                .read(self.offset(slot) + HEADER_BYTES, &mut payload)?;
            if crc32(&payload) == header.checksum {
                self.newest = Some((slot, header.sequence));
                return Ok(Some(payload));
            }
        }
        self.newest = None;
        Ok(None)
    }

    pub fn save(&mut self, payload: &[u8]) -> Result<(), RecordError> {
        let limit = self.max_payload();
        if payload.len() > limit {
            return Err(RecordError::TooLarge {
                length: payload.len(),
                limit,
            });
        }
        let newest = match self.newest {
            Some(newest) => Some(newest),
            None => self
                .headers()?
                .into_iter()
                .max_by_key(|(_, header)| header.sequence)
                .map(|(slot, header)| (slot, header.sequence)),
        };
        let (slot, sequence) = match newest {
            Some((slot, sequence)) => ((slot + 1) % SLOTS, sequence.wrapping_add(1)),
            None => (0, 1),
        };
        let offset = self.offset(slot);
        let used = (HEADER_BYTES + payload.len()).div_ceil(SECTOR_BYTES) * SECTOR_BYTES;
        self.flash.erase(offset, used)?;
        self.flash.write(offset + HEADER_BYTES, payload)?;
        let header = Header {
            sequence,
            length: payload.len(),
            checksum: crc32(payload),
        };
        self.flash.write(offset, &header.encode())?;
        self.newest = Some((slot, sequence));
        Ok(())
    }

    pub fn clear(&mut self) -> Result<(), PlatformError> {
        for slot in 0..SLOTS {
            self.flash.erase(self.offset(slot), SECTOR_BYTES)?;
        }
        self.newest = None;
        Ok(())
    }

    pub fn into_inner(self) -> F {
        self.flash
    }

    fn headers(&mut self) -> Result<Vec<(usize, Header)>, PlatformError> {
        let limit = self.max_payload();
        let mut found = Vec::new();
        for slot in 0..SLOTS {
            let mut bytes = [0; HEADER_BYTES];
            self.flash.read(self.offset(slot), &mut bytes)?;
            if let Some(header) = Header::decode(&bytes, limit) {
                found.push((slot, header));
            }
        }
        Ok(found)
    }

    fn offset(&self, slot: usize) -> usize {
        slot * self.slot_bytes
    }
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut remainder = u32::MAX;
    for &byte in bytes {
        remainder ^= u32::from(byte);
        for _ in 0..8 {
            let low_bit_set = remainder & 1 == 1;
            remainder >>= 1;
            if low_bit_set {
                remainder ^= CRC_POLYNOMIAL;
            }
        }
    }
    !remainder
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nor {
        bytes: Vec<u8>,
        fail_writes_after: Option<usize>,
    }

    impl Nor {
        fn new(capacity: usize) -> Self {
            Self {
                bytes: vec![0; capacity],
                fail_writes_after: None,
            }
        }
    }

    impl Flash for Nor {
        fn capacity(&self) -> usize {
            self.bytes.len()
        }

        fn read(&mut self, offset: usize, buffer: &mut [u8]) -> Result<(), PlatformError> {
            let source = self
                .bytes
                .get(offset..offset + buffer.len())
                .ok_or_else(|| PlatformError::new("read out of bounds"))?;
            buffer.copy_from_slice(source);
            Ok(())
        }

        fn erase(&mut self, offset: usize, length: usize) -> Result<(), PlatformError> {
            assert_eq!(offset % SECTOR_BYTES, 0);
            assert_eq!(length % SECTOR_BYTES, 0);
            self.bytes[offset..offset + length].fill(0xFF);
            Ok(())
        }

        fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), PlatformError> {
            if let Some(remaining) = self.fail_writes_after.as_mut() {
                if *remaining == 0 {
                    return Err(PlatformError::new("power lost"));
                }
                *remaining -= 1;
            }
            for (target, &byte) in self.bytes[offset..offset + data.len()].iter_mut().zip(data) {
                *target &= byte;
            }
            Ok(())
        }
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn empty_or_blank_flash_has_no_record() {
        assert_eq!(
            Records::new(Nor::new(4 * SECTOR_BYTES)).load().unwrap(),
            None
        );
        let mut erased = Nor::new(4 * SECTOR_BYTES);
        erased.bytes.fill(0xFF);
        assert_eq!(Records::new(erased).load().unwrap(), None);
    }

    #[test]
    fn saves_alternate_between_slots_and_the_newest_wins() {
        let mut records = Records::new(Nor::new(8 * SECTOR_BYTES));
        assert_eq!(records.max_payload(), 4 * SECTOR_BYTES - HEADER_BYTES);
        records.save(b"first").unwrap();
        records.save(&vec![7; 3 * SECTOR_BYTES]).unwrap();
        records.save(b"third").unwrap();
        let flash = records.into_inner();
        assert_eq!(&flash.bytes[HEADER_BYTES..HEADER_BYTES + 5], b"third");
        let mut reopened = Records::new(flash);
        assert_eq!(reopened.load().unwrap().unwrap(), b"third");
        reopened.save(b"fourth").unwrap();
        let mut again = Records::new(reopened.into_inner());
        assert_eq!(again.load().unwrap().unwrap(), b"fourth");
    }

    #[test]
    fn a_corrupted_newest_record_falls_back_to_the_previous_one() {
        let mut records = Records::new(Nor::new(8 * SECTOR_BYTES));
        records.save(b"older").unwrap();
        records.save(b"newer").unwrap();
        let mut flash = records.into_inner();
        let newer_slot = 4 * SECTOR_BYTES;
        flash.bytes[newer_slot + HEADER_BYTES] ^= 0x01;
        let mut reopened = Records::new(flash);
        assert_eq!(reopened.load().unwrap().unwrap(), b"older");

        let mut flash = reopened.into_inner();
        flash.bytes[HEADER_BYTES + 1] ^= 0x10;
        assert_eq!(Records::new(flash).load().unwrap(), None);
    }

    #[test]
    fn a_damaged_header_is_ignored() {
        let mut records = Records::new(Nor::new(8 * SECTOR_BYTES));
        records.save(b"only").unwrap();
        let mut flash = records.into_inner();
        flash.bytes[9] ^= 0x01;
        assert_eq!(Records::new(flash).load().unwrap(), None);
    }

    #[test]
    fn an_interrupted_save_keeps_the_previous_record() {
        let mut records = Records::new(Nor::new(8 * SECTOR_BYTES));
        records.save(b"kept").unwrap();
        let mut flash = records.into_inner();
        flash.fail_writes_after = Some(1);
        let mut interrupted = Records::new(flash);
        assert!(interrupted.save(b"lost").is_err());
        let mut flash = interrupted.into_inner();
        flash.fail_writes_after = None;
        let mut reopened = Records::new(flash);
        assert_eq!(reopened.load().unwrap().unwrap(), b"kept");
        reopened.save(b"next").unwrap();
        let mut again = Records::new(reopened.into_inner());
        assert_eq!(again.load().unwrap().unwrap(), b"next");
    }

    #[test]
    fn clearing_forgets_every_record() {
        let mut records = Records::new(Nor::new(8 * SECTOR_BYTES));
        records.save(b"one").unwrap();
        records.save(b"two").unwrap();
        records.clear().unwrap();
        assert_eq!(records.load().unwrap(), None);
        records.save(b"three").unwrap();
        assert_eq!(
            Records::new(records.into_inner()).load().unwrap().unwrap(),
            b"three"
        );
    }

    #[test]
    fn refuses_records_larger_than_a_slot() {
        let mut records = Records::new(Nor::new(2 * SECTOR_BYTES));
        let limit = records.max_payload();
        assert!(records.save(&vec![1; limit]).is_ok());
        assert!(matches!(
            records.save(&vec![1; limit + 1]),
            Err(RecordError::TooLarge { .. })
        ));
        assert_eq!(records.load().unwrap().unwrap().len(), limit);
    }
}
