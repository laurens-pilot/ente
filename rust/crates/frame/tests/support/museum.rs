use std::{
    io::{self, Cursor, Read},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use ente_core::{
    b64,
    crypto::{Key, blob, secretbox, stream},
};
use ente_frame::transport::{Method, Request, Response, Transport, TransportError};
use jpeg_encoder::{ColorType, Encoder};
use serde_json::{Value, json};

pub const COLLECTION_ID: i64 = 4242;
pub const OBJECT_ORIGIN: &str = "https://objects.museum.test";
const TOKEN_HEADER: &str = "X-Cast-Access-Token";
const DAY_MICROS: i64 = 86_400_000_000;

pub struct StoredFile {
    pub id: i64,
    entry: Value,
    thumbnail: Vec<u8>,
    original: Vec<u8>,
}

pub struct Upload<'a> {
    pub id: i64,
    pub file_type: i64,
    pub title: &'a str,
    pub dimensions: Option<(u32, u32)>,
    pub thumbnail: &'a [u8],
    pub original: &'a [u8],
}

pub struct Album {
    key: Key,
    pub name: String,
    pub files: Vec<StoredFile>,
    pub page_size: usize,
    clock: i64,
}

#[derive(Default)]
pub struct Codes {
    pub issued: usize,
    pub expire_first: usize,
    pub claim_after_polls: usize,
    current: Option<String>,
    keys: Option<(String, String)>,
    polls: usize,
}

pub struct State {
    pub album: Album,
    pub codes: Codes,
    pub token: Option<String>,
    pub revoked: bool,
    pub unreachable: bool,
    pub failing_status: Option<u16>,
    pub truncate_diff: bool,
    pub break_diff: bool,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Museum(Arc<Mutex<State>>);

impl Museum {
    pub fn new(name: &str) -> Self {
        Self(Arc::new(Mutex::new(State {
            album: Album {
                key: Key::generate(),
                name: name.to_owned(),
                files: Vec::new(),
                page_size: 2,
                clock: 0,
            },
            codes: Codes {
                claim_after_polls: 2,
                ..Codes::default()
            },
            token: None,
            revoked: false,
            unreachable: false,
            failing_status: None,
            truncate_diff: false,
            break_diff: false,
            requests: Vec::new(),
        })))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn transport(&self) -> MuseumTransport {
        MuseumTransport(self.clone())
    }

    pub fn add(&self, upload: &Upload<'_>) {
        let mut state = self.state();
        let album = &mut state.album;
        album.clock += 10;
        let updation_time = album.clock;
        let file_key = Key::generate();
        let encrypted_key = secretbox::encrypt(file_key.as_bytes(), &album.key);
        let metadata = json!({
            "fileType": upload.file_type,
            "creationTime": 1_700_000_000_000_000i64 - upload.id * DAY_MICROS,
            "title": upload.title,
        });
        let metadata = blob::encrypt(metadata.to_string().as_bytes(), &file_key)
            .unwrap_or_else(|error| panic!("metadata encryption failed: {error}"));
        let thumbnail = blob::encrypt(upload.thumbnail, &file_key)
            .unwrap_or_else(|error| panic!("thumbnail encryption failed: {error}"));
        let mut original = Vec::new();
        let original_header =
            stream::encrypt_file(&mut &upload.original[..], &mut original, &file_key)
                .unwrap_or_else(|error| panic!("original encryption failed: {error}"));
        let mut entry = json!({
            "id": upload.id,
            "ownerID": 1,
            "collectionID": COLLECTION_ID,
            "encryptedKey": b64::encode(&encrypted_key.encrypted_data),
            "keyDecryptionNonce": b64::encode(encrypted_key.nonce.as_bytes()),
            "file": { "decryptionHeader": b64::encode(original_header.as_bytes()) },
            "thumbnail": { "decryptionHeader": b64::encode(thumbnail.decryption_header.as_bytes()) },
            "metadata": {
                "encryptedData": b64::encode(&metadata.encrypted_data),
                "decryptionHeader": b64::encode(metadata.decryption_header.as_bytes()),
            },
            "info": { "fileSize": upload.original.len() },
            "isDeleted": false,
            "updationTime": updation_time,
        });
        if let Some((width, height)) = upload.dimensions {
            let public = blob::encrypt(
                json!({ "w": width, "h": height }).to_string().as_bytes(),
                &file_key,
            )
            .unwrap_or_else(|error| panic!("magic metadata encryption failed: {error}"));
            entry["pubMagicMetadata"] = json!({
                "version": 1,
                "count": 2,
                "data": b64::encode(&public.encrypted_data),
                "header": b64::encode(public.decryption_header.as_bytes()),
            });
        }
        album.files.retain(|file| file.id != upload.id);
        album.files.push(StoredFile {
            id: upload.id,
            entry,
            thumbnail: thumbnail.encrypted_data,
            original,
        });
    }

    pub fn add_photo(&self, id: i64) {
        let thumbnail = jpeg(48, 64, id);
        self.add(&Upload {
            id,
            file_type: 0,
            title: "photo.jpg",
            dimensions: None,
            thumbnail: &thumbnail,
            original: b"",
        });
    }

    pub fn add_video(&self, id: i64) {
        self.add(&Upload {
            id,
            file_type: 1,
            title: "clip.mp4",
            dimensions: None,
            thumbnail: &jpeg(48, 64, id),
            original: b"",
        });
    }

    pub fn delete(&self, id: i64) {
        let mut state = self.state();
        let album = &mut state.album;
        album.clock += 10;
        let updation_time = album.clock;
        if let Some(file) = album.files.iter_mut().find(|file| file.id == id) {
            file.entry = json!({
                "id": id,
                "collectionID": COLLECTION_ID,
                "isDeleted": true,
                "updationTime": updation_time,
                "metadata": { "encryptedData": "-", "decryptionHeader": "" },
            });
        }
    }

    pub fn diff_requests(&self) -> Vec<i64> {
        self.state()
            .requests
            .iter()
            .filter_map(|request| request.strip_prefix("GET /cast/diff?sinceTime="))
            .filter_map(|since| since.parse().ok())
            .collect()
    }

    fn respond(&self, request: &Request<'_>) -> Result<(u16, Vec<u8>), TransportError> {
        let mut state = self.state();
        let path = request
            .url
            .strip_prefix("https://museum.test")
            .unwrap_or(request.url);
        state.requests.push(format!(
            "{} {}",
            match request.method {
                Method::Get => "GET",
                Method::Post => "POST",
            },
            path.split("&sig").next().unwrap_or(path)
        ));
        if state.unreachable {
            return Err(TransportError::new("connection refused"));
        }
        if path == "/cast/device-info" {
            return Ok(state.register(request.body.unwrap_or_default()));
        }
        if let Some(code) = path.strip_prefix("/cast/cast-data/") {
            return Ok(state.poll(code));
        }
        if let Some(status) = state.failing_status {
            return Ok((status, br#"{"code":"UNAVAILABLE"}"#.to_vec()));
        }
        if let Some(object) = path.strip_prefix(OBJECT_ORIGIN) {
            return Ok(state.object(object));
        }
        let presented = request
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(TOKEN_HEADER))
            .map(|(_, value)| *value);
        if state.revoked || state.token.is_none() || presented != state.token.as_deref() {
            return Ok((401, br#"{"error":"invalid token"}"#.to_vec()));
        }
        Ok(state.authenticated(path))
    }
}

impl State {
    fn register(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        self.codes.issued += 1;
        let code = format!("CODE{:02}", self.codes.issued);
        self.codes.keys = Some((
            body["publicKey"].as_str().unwrap_or_default().to_owned(),
            body["pqPublicKey"].as_str().unwrap_or_default().to_owned(),
        ));
        self.codes.polls = 0;
        self.codes.current = Some(code.clone());
        (200, json!({ "deviceCode": code }).to_string().into_bytes())
    }

    fn poll(&mut self, code: &str) -> (u16, Vec<u8>) {
        if self.codes.current.as_deref() != Some(code) {
            return (404, br#"{"code":"NOT_FOUND"}"#.to_vec());
        }
        if self.codes.issued <= self.codes.expire_first {
            self.codes.current = None;
            return (404, br#"{"code":"NOT_FOUND"}"#.to_vec());
        }
        self.codes.polls += 1;
        let waiting = (200, br#"{"encCastData":null}"#.to_vec());
        if self.codes.polls < self.codes.claim_after_polls {
            return waiting;
        }
        let Some((public_key, pq_public_key)) = &self.codes.keys else {
            return waiting;
        };
        let prepared = ente_cast::prepare_payload(
            public_key,
            Some(pq_public_key),
            COLLECTION_ID,
            &b64::encode(self.album.key.as_bytes()),
        )
        .unwrap_or_else(|error| panic!("preparing the cast payload failed: {error}"));
        self.token = Some(prepared.cast_token);
        self.revoked = false;
        (
            200,
            json!({ "encCastData": prepared.encrypted_payload })
                .to_string()
                .into_bytes(),
        )
    }

    fn authenticated(&self, path: &str) -> (u16, Vec<u8>) {
        if path == "/cast/info" {
            let name = secretbox::encrypt(self.album.name.as_bytes(), &self.album.key);
            return (
                200,
                json!({ "collection": {
                    "id": COLLECTION_ID,
                    "encryptedName": b64::encode(&name.encrypted_data),
                    "nameDecryptionNonce": b64::encode(name.nonce.as_bytes()),
                }})
                .to_string()
                .into_bytes(),
            );
        }
        if let Some(query) = path.strip_prefix("/cast/diff?sinceTime=") {
            let since: i64 = query.parse().unwrap_or(0);
            let mut newer: Vec<&Value> = self
                .album
                .files
                .iter()
                .map(|file| &file.entry)
                .filter(|entry| entry["updationTime"].as_i64().unwrap_or(0) > since)
                .collect();
            newer.sort_by_key(|entry| entry["updationTime"].as_i64());
            let has_more = newer.len() > self.album.page_size;
            newer.truncate(self.album.page_size);
            let mut body = json!({ "diff": newer, "hasMore": has_more })
                .to_string()
                .into_bytes();
            if self.truncate_diff {
                body.truncate(body.len() / 2);
            }
            return (200, body);
        }
        for (prefix, kind) in [
            ("/cast/files/thumbnail/v3/", "thumbnails"),
            ("/cast/files/download/v3/", "originals"),
        ] {
            if let Some(id) = path.strip_prefix(prefix) {
                return (
                    200,
                    json!({ "url": format!("{OBJECT_ORIGIN}/{kind}/{id}?X-Signature=secret") })
                        .to_string()
                        .into_bytes(),
                );
            }
        }
        (404, Vec::new())
    }

    fn object(&self, path: &str) -> (u16, Vec<u8>) {
        let path = path.split('?').next().unwrap_or(path);
        let mut parts = path.trim_start_matches('/').split('/');
        let (Some(kind), Some(id)) = (
            parts.next(),
            parts.next().and_then(|id| id.parse::<i64>().ok()),
        ) else {
            return (404, Vec::new());
        };
        let Some(file) = self.album.files.iter().find(|file| file.id == id) else {
            return (404, Vec::new());
        };
        match kind {
            "thumbnails" => (200, file.thumbnail.clone()),
            "originals" => (200, file.original.clone()),
            _ => (404, Vec::new()),
        }
    }
}

pub struct MuseumTransport(Museum);

impl Transport for MuseumTransport {
    fn send(&mut self, request: &Request<'_>) -> Result<Response<'_>, TransportError> {
        let (status, body) = self.0.respond(request)?;
        let content_length = Some(body.len() as u64);
        let breaks = self.0.state().break_diff && request.url.contains("/cast/diff");
        let body: Box<dyn Read> = if breaks {
            let half = body.len() / 2;
            Box::new(Cursor::new(body[..half].to_vec()).chain(Broken))
        } else {
            Box::new(Cursor::new(body))
        };
        Ok(Response {
            status,
            location: None,
            content_length,
            body,
        })
    }
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("TLS read error"))
    }
}

pub fn jpeg(width: u16, height: u16, seed: i64) -> Vec<u8> {
    let tint = (seed.unsigned_abs() % 200) as u8;
    let rgb: Vec<u8> = (0..u32::from(width) * u32::from(height))
        .flat_map(|index| {
            let x = (index % u32::from(width)) as u8;
            [x.wrapping_mul(3), tint, 255 - x]
        })
        .collect();
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 60)
        .encode(&rgb, width, height, ColorType::Rgb)
        .unwrap_or_else(|error| panic!("JPEG encoding failed: {error}"));
    bytes
}
