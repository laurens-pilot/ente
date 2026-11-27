use std::{fmt, io::Read};

use ente_core::{
    b64,
    crypto::{Header, Key, Nonce, blob, secretbox, stream},
};
use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor},
};

use crate::{Error, Kind, Library, Photo, Result, library::Original};

const DELETED_METADATA: &str = "-";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteFile {
    id: i64,
    #[serde(default)]
    encrypted_key: String,
    #[serde(default)]
    key_decryption_nonce: String,
    #[serde(default)]
    metadata: Attributes,
    #[serde(default)]
    thumbnail: Attributes,
    #[serde(default)]
    file: Attributes,
    #[serde(default)]
    info: Option<Info>,
    #[serde(default)]
    is_deleted: bool,
    updation_time: i64,
    pub_magic_metadata: Option<MagicMetadata>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    #[serde(default)]
    encrypted_data: String,
    #[serde(default)]
    decryption_header: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    file_size: Option<u64>,
}

#[derive(Deserialize)]
struct MagicMetadata {
    data: String,
    header: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    file_type: Option<i64>,
    creation_time: Option<i64>,
    title: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicMetadata {
    edited_time: Option<i64>,
    offset_time: Option<String>,
    w: Option<u32>,
    h: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PageSummary {
    pub(crate) has_more: bool,
    pub(crate) max_updation_time: Option<i64>,
    pub(crate) upserted: usize,
    pub(crate) skipped: usize,
    pub(crate) removed: usize,
    pub(crate) invalid: usize,
}

pub(crate) fn apply_page(
    body: impl Read,
    collection_key: &Key,
    library: &mut Library,
) -> Result<PageSummary> {
    let mut deserializer = serde_json::Deserializer::from_reader(body);
    let mut summary = PageSummary::default();
    PageSeed {
        collection_key,
        library,
        summary: &mut summary,
    }
    .deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(summary)
}

pub(crate) fn decrypt_stream(data: &[u8], header: &Header, key: &Key) -> Result<Vec<u8>> {
    let mut decryptor = stream::Decryptor::new(header, key);
    let mut plaintext = Vec::with_capacity(data.len());
    let mut chunks = data.chunks(stream::DECRYPTION_CHUNK_SIZE).peekable();
    while let Some(chunk) = chunks.next() {
        let (decrypted, is_final) = decryptor.pull(chunk)?;
        plaintext.extend_from_slice(&decrypted);
        if is_final && chunks.peek().is_some() {
            return Err(Error::Crypto(ente_core::crypto::Error::StreamTrailingData));
        }
    }
    decryptor.finish()?;
    Ok(plaintext)
}

impl RemoteFile {
    fn apply(self, collection_key: &Key, library: &mut Library, summary: &mut PageSummary) {
        summary.max_updation_time = Some(
            summary
                .max_updation_time
                .map_or(self.updation_time, |time| time.max(self.updation_time)),
        );
        if self.is_deleted || self.metadata.encrypted_data == DELETED_METADATA {
            if library.remove(self.id) {
                summary.removed += 1;
            }
            return;
        }
        match self.interpret(collection_key) {
            Ok(Entry::Photo(photo)) => {
                library.upsert(photo);
                summary.upserted += 1;
            }
            Ok(Entry::Skipped(kind)) => {
                library.skip(self.id, kind);
                summary.skipped += 1;
            }
            Err(_) => {
                library.remove(self.id);
                summary.invalid += 1;
            }
        }
    }

    fn interpret(&self, collection_key: &Key) -> Result<Entry> {
        let key = Key::try_from_slice(&secretbox::decrypt(
            &b64::decode(&self.encrypted_key)?,
            &Nonce::try_from_slice(&b64::decode(&self.key_decryption_nonce)?)?,
            collection_key,
        )?)?;
        let metadata: Metadata = serde_json::from_slice(&blob::decrypt(
            &b64::decode(&self.metadata.encrypted_data)?,
            &Header::try_from_slice(&b64::decode(&self.metadata.decryption_header)?)?,
            &key,
        )?)?;
        let kind = Kind::from_file_type(metadata.file_type);
        if !kind.is_displayable() {
            return Ok(Entry::Skipped(kind));
        }
        Header::try_from_slice(&b64::decode(&self.thumbnail.decryption_header)?)?;
        let public = match &self.pub_magic_metadata {
            Some(magic) => serde_json::from_slice(&blob::decrypt(
                &b64::decode(&magic.data)?,
                &Header::try_from_slice(&b64::decode(&magic.header)?)?,
                &key,
            )?)?,
            None => PublicMetadata::default(),
        };
        let taken_at = public
            .edited_time
            .or(metadata.creation_time)
            .ok_or(Error::InvalidResponse("file metadata has no creation time"))?;
        let mut photo = Photo::new(
            self.id,
            kind,
            taken_at,
            &key,
            self.thumbnail.decryption_header.clone(),
        );
        photo.utc_offset_minutes = public.offset_time.as_deref().and_then(parse_offset);
        photo.width = public.w.filter(|&w| w > 0);
        photo.height = public.h.filter(|&h| h > 0);
        let header_is_valid = b64::decode(&self.file.decryption_header)
            .is_ok_and(|header| Header::try_from_slice(&header).is_ok());
        photo.original = header_is_valid.then(|| {
            Original::new(
                self.file.decryption_header.clone(),
                self.info.as_ref().and_then(|info| info.file_size),
                metadata.title.as_deref(),
            )
        });
        Ok(Entry::Photo(photo))
    }
}

enum Entry {
    Photo(Photo),
    Skipped(Kind),
}

fn parse_offset(offset: &str) -> Option<i32> {
    if offset == "Z" {
        return Some(0);
    }
    let (sign, rest) = match offset.as_bytes().first()? {
        b'+' => (1, &offset[1..]),
        b'-' => (-1, &offset[1..]),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':').unwrap_or((rest, "0"));
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    ((0..=14).contains(&hours) && (0..60).contains(&minutes))
        .then_some(sign * (hours * 60 + minutes))
}

struct PageSeed<'a> {
    collection_key: &'a Key,
    library: &'a mut Library,
    summary: &'a mut PageSummary,
}

impl<'de> DeserializeSeed<'de> for PageSeed<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for PageSeed<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a cast diff page")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut saw_diff = false;
        let mut has_more = None;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "diff" => {
                    map.next_value_seed(DiffSeed {
                        collection_key: self.collection_key,
                        library: self.library,
                        summary: self.summary,
                    })?;
                    saw_diff = true;
                }
                "hasMore" => has_more = Some(map.next_value::<bool>()?),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if !saw_diff {
            return Err(de::Error::missing_field("diff"));
        }
        self.summary.has_more = has_more.ok_or_else(|| de::Error::missing_field("hasMore"))?;
        Ok(())
    }
}

struct DiffSeed<'a> {
    collection_key: &'a Key,
    library: &'a mut Library,
    summary: &'a mut PageSummary,
}

impl<'de> DeserializeSeed<'de> for DiffSeed<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for DiffSeed<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list of files")
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(file) = seq.next_element::<RemoteFile>()? {
            file.apply(self.collection_key, self.library, self.summary);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub(crate) struct FileFixture {
        pub(crate) id: i64,
        pub(crate) file_type: i64,
        pub(crate) creation_time: i64,
        pub(crate) updation_time: i64,
        pub(crate) dimensions: Option<(u32, u32)>,
        pub(crate) thumbnail: Vec<u8>,
    }

    impl FileFixture {
        pub(crate) fn image(id: i64, updation_time: i64) -> Self {
            Self {
                id,
                file_type: 0,
                creation_time: 1_700_000_000_000_000,
                updation_time,
                dimensions: None,
                thumbnail: b"thumbnail".to_vec(),
            }
        }

        pub(crate) fn encode(&self, collection_key: &Key) -> (Value, Vec<u8>) {
            let file_key = Key::generate();
            let encrypted_key = secretbox::encrypt(file_key.as_bytes(), collection_key);
            let metadata = blob::encrypt(
                &serde_json::to_vec(&json!({
                    "fileType": self.file_type,
                    "creationTime": self.creation_time,
                    "title": "IMG_0001.JPG",
                }))
                .unwrap(),
                &file_key,
            )
            .unwrap();
            let thumbnail = blob::encrypt(&self.thumbnail, &file_key).unwrap();
            let mut value = json!({
                "id": self.id,
                "ownerID": 1,
                "collectionID": 9,
                "encryptedKey": b64::encode(&encrypted_key.encrypted_data),
                "keyDecryptionNonce": b64::encode(encrypted_key.nonce.as_bytes()),
                "file": { "decryptionHeader": b64::encode(&[1; 24]), "size": 10 },
                "thumbnail": {
                    "decryptionHeader": b64::encode(thumbnail.decryption_header.as_bytes()),
                    "size": thumbnail.encrypted_data.len(),
                },
                "metadata": {
                    "encryptedData": b64::encode(&metadata.encrypted_data),
                    "decryptionHeader": b64::encode(metadata.decryption_header.as_bytes()),
                },
                "isDeleted": false,
                "updationTime": self.updation_time,
                "info": { "fileSize": 100, "thumbSize": 10 },
            });
            if let Some((w, h)) = self.dimensions {
                let public = blob::encrypt(
                    &serde_json::to_vec(&json!({ "w": w, "h": h, "offsetTime": "+05:30" }))
                        .unwrap(),
                    &file_key,
                )
                .unwrap();
                value["pubMagicMetadata"] = json!({
                    "version": 1,
                    "count": 3,
                    "data": b64::encode(&public.encrypted_data),
                    "header": b64::encode(public.decryption_header.as_bytes()),
                });
            }
            (value, thumbnail.encrypted_data)
        }
    }

    pub(crate) fn deleted(id: i64, updation_time: i64) -> Value {
        json!({
            "id": id,
            "ownerID": 1,
            "collectionID": 9,
            "encryptedKey": "",
            "keyDecryptionNonce": "",
            "file": { "decryptionHeader": "", "size": 0 },
            "thumbnail": { "decryptionHeader": "", "size": 0 },
            "metadata": { "encryptedData": "-", "decryptionHeader": "", "size": 0 },
            "isDeleted": true,
            "updationTime": updation_time,
        })
    }

    fn apply(collection_key: &Key, library: &mut Library, page: Value) -> PageSummary {
        apply_page(page.to_string().as_bytes(), collection_key, library).unwrap()
    }

    #[test]
    fn applies_images_and_skips_videos() {
        let collection_key = Key::generate();
        let mut library = Library::default();
        let image = FileFixture {
            dimensions: Some((3000, 4000)),
            ..FileFixture::image(1, 10)
        };
        let live = FileFixture {
            file_type: 2,
            ..FileFixture::image(2, 30)
        };
        let video = FileFixture {
            file_type: 1,
            ..FileFixture::image(3, 20)
        };
        let page = json!({
            "diff": [
                image.encode(&collection_key).0,
                live.encode(&collection_key).0,
                video.encode(&collection_key).0,
            ],
            "hasMore": true,
        });
        let summary = apply(&collection_key, &mut library, page);
        assert_eq!(
            summary,
            PageSummary {
                has_more: true,
                max_updation_time: Some(30),
                upserted: 2,
                skipped: 1,
                removed: 0,
                invalid: 0,
            }
        );
        let photo = library.photo(1).unwrap();
        assert_eq!(photo.kind, Kind::Image);
        assert_eq!((photo.width, photo.height), (Some(3000), Some(4000)));
        assert_eq!(photo.utc_offset_minutes, Some(330));
        let original = photo.original.as_ref().unwrap();
        assert_eq!(original.size, Some(100));
        assert_eq!(original.extension.as_deref(), Some("jpg"));
        assert_eq!(original.header().unwrap().as_bytes(), &[1; 24]);
        assert_eq!(photo.taken_at_micros, 1_700_000_000_000_000);
        assert_eq!(library.photo(2).unwrap().kind, Kind::LivePhoto);
        assert!(library.photo(3).is_none());
        assert_eq!(library.counts().videos, 1);
    }

    #[test]
    fn removes_deleted_files() {
        let collection_key = Key::generate();
        let mut library = Library::default();
        apply(
            &collection_key,
            &mut library,
            json!({ "diff": [FileFixture::image(1, 10).encode(&collection_key).0], "hasMore": false }),
        );
        let summary = apply(
            &collection_key,
            &mut library,
            json!({ "diff": [deleted(1, 11)], "hasMore": false }),
        );
        assert_eq!(summary.removed, 1);
        assert!(library.is_empty());
    }

    #[test]
    fn counts_undecryptable_files_without_failing_the_page() {
        let collection_key = Key::generate();
        let mut library = Library::default();
        let (foreign, _) = FileFixture::image(1, 10).encode(&Key::generate());
        let summary = apply(
            &collection_key,
            &mut library,
            json!({ "diff": [foreign, FileFixture::image(2, 12).encode(&collection_key).0], "hasMore": false }),
        );
        assert_eq!(summary.invalid, 1);
        assert_eq!(summary.upserted, 1);
        assert_eq!(summary.max_updation_time, Some(12));
    }

    #[test]
    fn rejects_pages_without_required_fields() {
        let collection_key = Key::generate();
        let mut library = Library::default();
        assert!(apply_page(&b"{\"diff\": []}"[..], &collection_key, &mut library).is_err());
        assert!(apply_page(&b"{\"hasMore\": false}"[..], &collection_key, &mut library).is_err());
        assert!(apply_page(&b"[]"[..], &collection_key, &mut library).is_err());
        assert!(
            apply_page(
                &b"{\"diff\": null, \"hasMore\": false}"[..],
                &collection_key,
                &mut library
            )
            .is_ok()
        );
    }

    #[test]
    fn decrypts_single_and_multi_chunk_streams() {
        let key = Key::generate();
        for length in [0, 10, stream::ENCRYPTION_CHUNK_SIZE + 5] {
            let plaintext: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
            let mut encrypted = Vec::new();
            let header = stream::encrypt_file(&mut &plaintext[..], &mut encrypted, &key).unwrap();
            assert_eq!(
                decrypt_stream(&encrypted, &header, &key).unwrap(),
                plaintext
            );
            if !encrypted.is_empty() {
                let truncated = &encrypted[..encrypted.len().min(stream::DECRYPTION_CHUNK_SIZE)];
                if length > stream::ENCRYPTION_CHUNK_SIZE {
                    assert!(decrypt_stream(truncated, &header, &key).is_err());
                }
            }
        }
        let blob = blob::encrypt(b"thumbnail", &key).unwrap();
        assert_eq!(
            decrypt_stream(&blob.encrypted_data, &blob.decryption_header, &key).unwrap(),
            b"thumbnail"
        );
        assert!(
            decrypt_stream(
                &blob.encrypted_data,
                &blob.decryption_header,
                &Key::generate()
            )
            .is_err()
        );
    }

    #[test]
    fn parses_offsets() {
        assert_eq!(parse_offset("+05:30"), Some(330));
        assert_eq!(parse_offset("-08:00"), Some(-480));
        assert_eq!(parse_offset("Z"), Some(0));
        assert_eq!(parse_offset("+15:00"), None);
        assert_eq!(parse_offset("05:30"), None);
    }
}
