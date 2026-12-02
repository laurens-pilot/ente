use std::{
    io::Read,
    time::{Duration, Instant},
};

use ente_cast::ReceiverCredentials;
use ente_core::{
    b64,
    crypto::{Nonce, secretbox, stream},
};
use serde::{
    Deserialize,
    de::{DeserializeOwned, IgnoredAny},
};

use crate::{
    Error, Library, Pairing, PairingStatus, PanelProfile, Photo, Result,
    image::{ImageError, Rendered, RowSource, decode_original, render},
    library::MAX_ORIGINAL_BYTES,
    remote::{apply_page, decrypt_stream},
    transport::{Method, Request, Response, Transport},
};

pub const DEFAULT_ENDPOINT: &str = ente_core::urls::PRODUCTION_API_ORIGIN;

const CAST_TOKEN_HEADER: &str = "X-Cast-Access-Token";
const JSON_HEADERS: &[(&str, &str)] = &[("Content-Type", "application/json")];
const SMALL_RESPONSE_BYTES: u64 = 64 * 1024;
const DIFF_PAGE_BYTES: u64 = 64 * 1024 * 1024;
const THUMBNAIL_BYTES: u64 = 4 * 1024 * 1024;
const DIFF_READ_BUFFER_BYTES: usize = 16 * 1024;
const MAX_DEVICE_CODE_LENGTH: usize = 16;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SyncSummary {
    pub pages: usize,
    pub upserted: usize,
    pub skipped: usize,
    pub removed: usize,
    pub invalid: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Original,
    Thumbnail,
}

#[derive(Debug)]
pub struct Shown {
    pub rendered: Rendered,
    pub source: Source,
    pub fallback: Option<Error>,
    pub fetched_in: Duration,
    pub rendered_in: Duration,
}

pub struct Client<T> {
    transport: T,
    endpoint: String,
}

impl<T: Transport> Client<T> {
    pub fn new(transport: T, endpoint: &str) -> Self {
        Self {
            transport,
            endpoint: endpoint.trim_end_matches('/').to_owned(),
        }
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn register(&mut self, receiver: &ReceiverCredentials) -> Result<String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Registered {
            device_code: String,
        }
        let body = serde_json::to_vec(&serde_json::json!({
            "publicKey": receiver.public_key(),
            "pqPublicKey": receiver.pq_public_key(),
        }))?;
        let url = self.url("/cast/device-info");
        let response = self.transport.send(&Request {
            method: Method::Post,
            url: &url,
            headers: JSON_HEADERS,
            body: Some(&body),
        })?;
        let registered: Registered = match response.status {
            200 => read_json(response)?,
            status => return Err(Error::Status(status)),
        };
        let code = registered.device_code;
        if code.is_empty()
            || code.len() > MAX_DEVICE_CODE_LENGTH
            || !code.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(Error::InvalidResponse("device code"));
        }
        Ok(code)
    }

    pub fn pairing_status(
        &mut self,
        code: &str,
        receiver: &ReceiverCredentials,
    ) -> Result<PairingStatus> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct CastData {
            enc_cast_data: Option<String>,
        }
        let url = self.url(&format!("/cast/cast-data/{code}"));
        let response = self.transport.send(&Request {
            method: Method::Get,
            url: &url,
            headers: &[],
            body: None,
        })?;
        let data: CastData = match response.status {
            200 => read_json(response)?,
            404 => return Ok(PairingStatus::Expired),
            status => return Err(Error::Status(status)),
        };
        match data.enc_cast_data.filter(|data| !data.is_empty()) {
            Some(encrypted) => Ok(PairingStatus::Paired(Pairing::from_payload(
                receiver.open_payload(&encrypted)?,
            )?)),
            None => Ok(PairingStatus::Waiting),
        }
    }

    pub fn album_name(&mut self, pairing: &Pairing) -> Result<String> {
        #[derive(Deserialize)]
        struct Info {
            collection: Collection,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Collection {
            name: Option<String>,
            encrypted_name: Option<String>,
            name_decryption_nonce: Option<String>,
        }
        let response = self.authenticated(pairing, "/cast/info")?;
        let Info { collection } = read_json(response)?;
        if let Some(name) = collection.name.filter(|name| !name.is_empty()) {
            return Ok(name);
        }
        let (Some(encrypted), Some(nonce)) =
            (collection.encrypted_name, collection.name_decryption_nonce)
        else {
            return Err(Error::InvalidResponse("collection name"));
        };
        let name = secretbox::decrypt(
            &b64::decode(&encrypted)?,
            &Nonce::try_from_slice(&b64::decode(&nonce)?)?,
            &pairing.collection_key()?,
        )?;
        String::from_utf8(name).map_err(|_| Error::InvalidResponse("collection name"))
    }

    pub fn sync(&mut self, pairing: &Pairing, library: &mut Library) -> Result<SyncSummary> {
        library.reset_for(pairing.collection_id());
        let collection_key = pairing.collection_key()?;
        let mut summary = SyncSummary::default();
        loop {
            let since = library.cursor();
            let response = self.authenticated(pairing, &format!("/cast/diff?sinceTime={since}"))?;
            let body = read_whole_page(response)?;
            serde_json::from_slice::<IgnoredAny>(&body)?;
            let page = apply_page(&body[..], &collection_key, library)?;
            summary.pages += 1;
            summary.upserted += page.upserted;
            summary.skipped += page.skipped;
            summary.removed += page.removed;
            summary.invalid += page.invalid;
            let cursor = page.max_updation_time.unwrap_or(since).max(since);
            if page.has_more && cursor <= since {
                return Err(Error::CursorDidNotAdvance);
            }
            library.set_cursor(cursor);
            if !page.has_more {
                return Ok(summary);
            }
        }
    }

    pub fn thumbnail(&mut self, pairing: &Pairing, photo: &Photo) -> Result<Vec<u8>> {
        let encrypted = self.encrypted_thumbnail(pairing, photo.id)?;
        decrypt_stream(&encrypted, &photo.thumbnail_header()?, &photo.file_key()?)
    }

    pub fn render_photo(
        &mut self,
        pairing: &Pairing,
        photo: &Photo,
        profile: &PanelProfile,
        originals: bool,
    ) -> Result<Shown> {
        let fallback = if originals && photo.wants_original(profile) {
            match self.render_original(pairing, photo, profile) {
                Ok(shown) => return Ok(shown),
                Err(error) if error.is_unpaired() => return Err(error),
                Err(error) => Some(error),
            }
        } else {
            None
        };
        let started = Instant::now();
        let jpeg = self.thumbnail(pairing, photo)?;
        let fetched_in = started.elapsed();
        let started = Instant::now();
        let rendered = render_thumbnail(&jpeg, profile)?;
        Ok(Shown {
            rendered,
            source: Source::Thumbnail,
            fallback,
            fetched_in,
            rendered_in: started.elapsed(),
        })
    }

    fn render_original(
        &mut self,
        pairing: &Pairing,
        photo: &Photo,
        profile: &PanelProfile,
    ) -> Result<Shown> {
        let started = Instant::now();
        #[cfg(feature = "heic")]
        if let Some(original) = photo
            .original
            .as_ref()
            .filter(|original| original.is_heic())
        {
            let size = original
                .size
                .ok_or(Error::InvalidResponse("HEIC original without a size"))?;
            let mut image = self.original(pairing, photo, |body| {
                crate::image::decode_heic(body, size, profile.width, profile.height)
            })?;
            let source_size = image.source_size();
            return show_original(&mut image, source_size, profile, started);
        }
        let mut canvas = self.original(pairing, photo, |body| {
            decode_original(body, profile.width, profile.height)
        })?;
        let source_size = canvas.source_size();
        show_original(&mut canvas, source_size, profile, started)
    }

    pub fn original<V>(
        &mut self,
        pairing: &Pairing,
        photo: &Photo,
        decode: impl FnOnce(&mut dyn Read) -> std::result::Result<V, ImageError>,
    ) -> Result<V> {
        let original = photo
            .original
            .as_ref()
            .ok_or(Error::InvalidResponse("file has no original"))?;
        let (header, key) = (original.header()?, photo.file_key()?);
        let url = self.url(&format!("/cast/files/download/v3/{}", photo.id));
        let response = self.send_authenticated(pairing, &url)?;
        let object_url = match response.status {
            200 => read_json::<SignedUrl>(response)?.url,
            _ => return Err(authenticated_error(response)),
        };
        let response = self.transport.send(&Request {
            method: Method::Get,
            url: &object_url,
            headers: &[],
            body: None,
        })?;
        if response.status != 200 {
            return Err(Error::Status(response.status));
        }
        let encrypted_limit = stream::estimate_encrypted_size(MAX_ORIGINAL_BYTES as usize) as u64;
        let body = limited(response, encrypted_limit)?;
        let mut plaintext = stream::UnverifiedReader::new(&header, &key, body);
        let decoded = decode(&mut plaintext)?;
        plaintext.finish()?;
        Ok(decoded)
    }

    fn encrypted_thumbnail(&mut self, pairing: &Pairing, id: i64) -> Result<Vec<u8>> {
        let url = self.url(&format!("/cast/files/thumbnail/v3/{id}"));
        let response = self.send_authenticated(pairing, &url)?;
        let object_url = match response.status {
            200 => read_json::<SignedUrl>(response)?.url,
            404 => {
                drop(response);
                return self.legacy_thumbnail(pairing, id);
            }
            _ => return Err(authenticated_error(response)),
        };
        self.object(&object_url)
    }

    fn legacy_thumbnail(&mut self, pairing: &Pairing, id: i64) -> Result<Vec<u8>> {
        let url = self.url(&format!("/cast/files/preview/{id}"));
        let response = self.send_authenticated(pairing, &url)?;
        match response.status {
            200 => read_limited(response, THUMBNAIL_BYTES),
            301 | 302 | 303 | 307 | 308 => {
                let location = response
                    .location
                    .clone()
                    .ok_or(Error::InvalidResponse("redirect without location"))?;
                drop(response);
                self.object(&location)
            }
            _ => Err(authenticated_error(response)),
        }
    }

    fn object(&mut self, url: &str) -> Result<Vec<u8>> {
        let response = self.transport.send(&Request {
            method: Method::Get,
            url,
            headers: &[],
            body: None,
        })?;
        match response.status {
            200 => read_limited(response, THUMBNAIL_BYTES),
            status => Err(Error::Status(status)),
        }
    }

    fn authenticated(&mut self, pairing: &Pairing, path: &str) -> Result<Response<'_>> {
        let url = self.url(path);
        let response = self.send_authenticated(pairing, &url)?;
        match response.status {
            200 => Ok(response),
            _ => Err(authenticated_error(response)),
        }
    }

    fn send_authenticated(&mut self, pairing: &Pairing, url: &str) -> Result<Response<'_>> {
        Ok(self.transport.send(&Request {
            method: Method::Get,
            url,
            headers: &[(CAST_TOKEN_HEADER, pairing.cast_token())],
            body: None,
        })?)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.endpoint)
    }
}

#[derive(Deserialize)]
struct SignedUrl {
    url: String,
}

fn show_original(
    source: &mut dyn RowSource,
    (source_width, source_height): (u32, u32),
    profile: &PanelProfile,
    started: Instant,
) -> Result<Shown> {
    let fetched_in = started.elapsed();
    let started = Instant::now();
    let frame = render(source, profile)?;
    Ok(Shown {
        rendered: Rendered {
            frame,
            source_width,
            source_height,
        },
        source: Source::Original,
        fallback: None,
        fetched_in,
        rendered_in: started.elapsed(),
    })
}

fn render_thumbnail(
    jpeg: &[u8],
    profile: &PanelProfile,
) -> std::result::Result<Rendered, ImageError> {
    let mut canvas = decode_original(&mut &jpeg[..], profile.width, profile.height)?;
    let frame = render(&mut canvas, profile)?;
    let (source_width, source_height) = canvas.source_size();
    Ok(Rendered {
        frame,
        source_width,
        source_height,
    })
}

fn authenticated_error(response: Response<'_>) -> Error {
    #[derive(Deserialize)]
    struct Rejection {
        #[serde(rename = "error")]
        _error: String,
    }
    let status = response.status;
    if status == 401 && read_json::<Rejection>(response).is_ok() {
        return Error::Unpaired;
    }
    Error::Status(status)
}

fn limited(response: Response<'_>, maximum: u64) -> Result<impl Read + '_> {
    if response
        .content_length
        .is_some_and(|length| length > maximum)
    {
        return Err(Error::TooLarge(maximum));
    }
    Ok(LimitedReader {
        inner: response.body,
        remaining: maximum,
    })
}

fn read_whole_page(response: Response<'_>) -> Result<Vec<u8>> {
    let capacity = response.content_length.unwrap_or(0).min(DIFF_PAGE_BYTES);
    let mut page = Vec::with_capacity(usize::try_from(capacity).unwrap_or(0));
    let mut body = limited(response, DIFF_PAGE_BYTES)?;
    let mut chunk = vec![0; DIFF_READ_BUFFER_BYTES];
    loop {
        match body.read(&mut chunk) {
            Ok(0) => return Ok(page),
            Ok(read) => page.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
}

fn read_limited(response: Response<'_>, maximum: u64) -> Result<Vec<u8>> {
    let capacity = response.content_length.unwrap_or(0).min(maximum);
    let mut body = Vec::with_capacity(usize::try_from(capacity).unwrap_or(0));
    limited(response, maximum)?.read_to_end(&mut body)?;
    Ok(body)
}

fn read_json<V: DeserializeOwned>(response: Response<'_>) -> Result<V> {
    Ok(serde_json::from_slice(&read_limited(
        response,
        SMALL_RESPONSE_BYTES,
    )?)?)
}

struct LimitedReader<R> {
    inner: R,
    remaining: u64,
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            let mut probe = [0; 1];
            return match self.inner.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(std::io::Error::new(
                    std::io::ErrorKind::FileTooLarge,
                    "response body exceeds its limit",
                )),
            };
        }
        let length = buffer
            .len()
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let read = self.inner.read(&mut buffer[..length])?;
        self.remaining -= read as u64;
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_reader_rejects_overflow() {
        let mut exact = LimitedReader {
            inner: &b"abc"[..],
            remaining: 3,
        };
        let mut body = Vec::new();
        exact.read_to_end(&mut body).unwrap();
        assert_eq!(body, b"abc");

        let mut over = LimitedReader {
            inner: &b"abcd"[..],
            remaining: 3,
        };
        let error = over.read_to_end(&mut Vec::new()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
    }
}
