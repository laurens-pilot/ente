#![cfg(test)]

#[path = "../examples/frame_sim/http.rs"]
mod http;

use ente_core::{
    b64,
    crypto::{Key, blob, secretbox, stream},
};
use ente_frame::{
    Client, Error, Kind, Library, LocalTime, Pairing, PairingStatus, Panel, Picker,
    ReceiverCredentials, Source, image::render_jpeg,
};
use http::BlockingTransport;
use jpeg_encoder::{ColorType, Encoder};
use mockito::{Matcher, Server, ServerGuard};
use serde_json::{Value, json};

const TOKEN_HEADER: &str = "x-cast-access-token";

struct Album {
    key: Key,
    pairing: Pairing,
    token: String,
}

impl Album {
    fn new() -> Self {
        let receiver = ReceiverCredentials::generate();
        let key = Key::generate();
        let prepared = ente_cast::prepare_payload(
            &receiver.public_key(),
            Some(&receiver.pq_public_key()),
            42,
            &b64::encode(key.as_bytes()),
        )
        .unwrap();
        let pairing =
            Pairing::from_payload(receiver.open_payload(&prepared.encrypted_payload).unwrap())
                .unwrap();
        Self {
            key,
            pairing,
            token: prepared.cast_token,
        }
    }

    fn file(
        &self,
        id: i64,
        file_type: i64,
        updation_time: i64,
        thumbnail: &[u8],
    ) -> (Value, Vec<u8>) {
        let (entry, thumbnail, _) =
            self.file_with_original(id, file_type, updation_time, "a.jpg", thumbnail, b"");
        (entry, thumbnail)
    }

    fn file_with_original(
        &self,
        id: i64,
        file_type: i64,
        updation_time: i64,
        title: &str,
        thumbnail: &[u8],
        original: &[u8],
    ) -> (Value, Vec<u8>, Vec<u8>) {
        let file_key = Key::generate();
        let encrypted_key = secretbox::encrypt(file_key.as_bytes(), &self.key);
        let metadata = blob::encrypt(
            json!({ "fileType": file_type, "creationTime": 1_600_000_000_000_000i64, "title": title })
                .to_string()
                .as_bytes(),
            &file_key,
        )
        .unwrap();
        let thumbnail = blob::encrypt(thumbnail, &file_key).unwrap();
        let mut encrypted_original = Vec::new();
        let original_header =
            stream::encrypt_file(&mut &original[..], &mut encrypted_original, &file_key).unwrap();
        let entry = json!({
            "id": id,
            "ownerID": 1,
            "collectionID": 42,
            "encryptedKey": b64::encode(&encrypted_key.encrypted_data),
            "keyDecryptionNonce": b64::encode(encrypted_key.nonce.as_bytes()),
            "file": { "decryptionHeader": b64::encode(original_header.as_bytes()) },
            "thumbnail": { "decryptionHeader": b64::encode(thumbnail.decryption_header.as_bytes()) },
            "metadata": {
                "encryptedData": b64::encode(&metadata.encrypted_data),
                "decryptionHeader": b64::encode(metadata.decryption_header.as_bytes()),
            },
            "info": { "fileSize": original.len(), "thumbSize": thumbnail.encrypted_data.len() },
            "isDeleted": false,
            "updationTime": updation_time,
        });
        (entry, thumbnail.encrypted_data, encrypted_original)
    }
}

fn client(server: &ServerGuard) -> Client<BlockingTransport> {
    Client::new(
        BlockingTransport::new().unwrap(),
        &format!("{}/", server.url()),
    )
}

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    encode(width, height, false)
}

fn encode(width: u16, height: u16, progressive: bool) -> Vec<u8> {
    let rgb: Vec<u8> = (0..u32::from(width) * u32::from(height))
        .flat_map(|index| {
            let x = (index % u32::from(width)) as u8;
            [x, 128, 255 - x]
        })
        .collect();
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 50);
    encoder.set_progressive(progressive);
    encoder.encode(&rgb, width, height, ColorType::Rgb).unwrap();
    bytes
}

struct OriginalCase {
    server: ServerGuard,
    album: Album,
    library: Library,
    download: mockito::Mock,
    thumbnail: mockito::Mock,
}

impl OriginalCase {
    fn new(title: &str, original: &[u8], tamper: Option<usize>) -> Self {
        let mut server = Server::new();
        let album = Album::new();
        let (entry, thumbnail, mut encrypted) =
            album.file_with_original(7, 0, 5, title, &jpeg(96, 128), original);
        if let Some(position) = tamper {
            encrypted[position] ^= 0x01;
        }
        server
            .mock("GET", "/cast/diff")
            .match_query(Matcher::Any)
            .with_body(json!({ "diff": [entry], "hasMore": false }).to_string())
            .create();
        let download = server
            .mock("GET", "/cast/files/download/v3/7")
            .match_header(TOKEN_HEADER, album.token.as_str())
            .with_body(
                json!({ "url": format!("{}/originals/7?sig=abc", server.url()) }).to_string(),
            )
            .create();
        server
            .mock("GET", "/originals/7")
            .match_query(Matcher::UrlEncoded("sig".into(), "abc".into()))
            .match_header(TOKEN_HEADER, Matcher::Missing)
            .with_body(encrypted)
            .create();
        server
            .mock("GET", "/cast/files/thumbnail/v3/7")
            .with_body(json!({ "url": format!("{}/thumbnails/7", server.url()) }).to_string())
            .create();
        let thumbnail = server
            .mock("GET", "/thumbnails/7")
            .match_header(TOKEN_HEADER, Matcher::Missing)
            .with_body(thumbnail)
            .create();
        let mut library = Library::default();
        client(&server).sync(&album.pairing, &mut library).unwrap();
        Self {
            server,
            album,
            library,
            download,
            thumbnail,
        }
    }

    fn render(&self, originals: bool) -> ente_frame::Result<ente_frame::Shown> {
        let photo = self.library.photo(7).unwrap();
        client(&self.server).render_photo(
            &self.album.pairing,
            photo,
            &Panel::Spectra6In13_3.profile(),
            originals,
        )
    }
}

#[test]
fn pairs_through_registration_and_polling() {
    let mut server = Server::new();
    let receiver = ReceiverCredentials::generate();
    let register = server
        .mock("POST", "/cast/device-info")
        .match_header("content-type", "application/json")
        .match_body(Matcher::Json(json!({
            "publicKey": receiver.public_key(),
            "pqPublicKey": receiver.pq_public_key(),
        })))
        .with_body(r#"{"deviceCode":"AB12CD"}"#)
        .create();
    let mut client = client(&server);
    let code = client.register(&receiver).unwrap();
    assert_eq!(code, "AB12CD");
    register.assert();

    let waiting = server
        .mock("GET", "/cast/cast-data/AB12CD")
        .with_body(r#"{"encCastData":null}"#)
        .expect(1)
        .create();
    assert_eq!(
        client.pairing_status(&code, &receiver).unwrap(),
        PairingStatus::Waiting
    );
    waiting.assert();
    waiting.remove();

    let key = Key::generate();
    let prepared = ente_cast::prepare_payload(
        &receiver.public_key(),
        Some(&receiver.pq_public_key()),
        77,
        &b64::encode(key.as_bytes()),
    )
    .unwrap();
    let claimed = server
        .mock("GET", "/cast/cast-data/AB12CD")
        .with_body(json!({ "encCastData": prepared.encrypted_payload }).to_string())
        .create();
    let PairingStatus::Paired(pairing) = client.pairing_status(&code, &receiver).unwrap() else {
        panic!("expected a pairing");
    };
    assert_eq!(pairing.collection_id(), 77);
    let stored = serde_json::to_value(&pairing).unwrap();
    assert_eq!(stored["castToken"], prepared.cast_token);
    assert_eq!(stored["collectionKey"], b64::encode(key.as_bytes()));
    claimed.remove();

    server
        .mock("GET", "/cast/cast-data/AB12CD")
        .with_status(404)
        .with_body(r#"{"code":"NOT_FOUND"}"#)
        .create();
    assert_eq!(
        client.pairing_status(&code, &receiver).unwrap(),
        PairingStatus::Expired
    );
}

#[test]
fn rejects_malformed_registration_and_foreign_payloads() {
    let mut server = Server::new();
    let receiver = ReceiverCredentials::generate();
    server
        .mock("POST", "/cast/device-info")
        .with_body(r#"{"deviceCode":"../x"}"#)
        .create();
    assert!(client(&server).register(&receiver).is_err());

    let other = ReceiverCredentials::generate();
    let prepared = ente_cast::prepare_payload(
        &other.public_key(),
        Some(&other.pq_public_key()),
        1,
        &b64::encode(Key::generate().as_bytes()),
    )
    .unwrap();
    server
        .mock("GET", "/cast/cast-data/AB12CD")
        .with_body(json!({ "encCastData": prepared.encrypted_payload }).to_string())
        .create();
    assert!(client(&server).pairing_status("AB12CD", &receiver).is_err());
}

#[test]
fn syncs_every_diff_page() {
    let mut server = Server::new();
    let album = Album::new();
    let (image, _) = album.file(1, 0, 10, b"one");
    let (video, _) = album.file(2, 1, 20, b"two");
    let (live, _) = album.file(3, 2, 30, b"three");
    let first = server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::UrlEncoded("sinceTime".into(), "0".into()))
        .match_header(TOKEN_HEADER, album.token.as_str())
        .with_body(json!({ "diff": [image, video], "hasMore": true }).to_string())
        .create();
    let second = server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::UrlEncoded("sinceTime".into(), "20".into()))
        .match_header(TOKEN_HEADER, album.token.as_str())
        .with_body(
            json!({
                "diff": [live, {
                    "id": 1, "isDeleted": true, "updationTime": 40,
                    "metadata": { "encryptedData": "-", "decryptionHeader": "" },
                }],
                "hasMore": false,
            })
            .to_string(),
        )
        .create();
    let mut library = Library::default();
    let summary = client(&server).sync(&album.pairing, &mut library).unwrap();
    first.assert();
    second.assert();
    assert_eq!(summary.pages, 2);
    assert_eq!(library.cursor(), 40);
    assert_eq!(library.len(), 1);
    assert_eq!(library.photo(3).unwrap().kind, Kind::LivePhoto);
    assert_eq!(library.counts().videos, 1);
    assert_eq!(library.collection_id(), Some(42));

    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::UrlEncoded("sinceTime".into(), "40".into()))
        .with_body(r#"{"diff":null,"hasMore":false}"#)
        .create();
    let summary = client(&server).sync(&album.pairing, &mut library).unwrap();
    assert_eq!(summary.pages, 1);
    assert_eq!(library.cursor(), 40);
}

#[test]
fn stops_when_the_cursor_does_not_advance() {
    let mut server = Server::new();
    let album = Album::new();
    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::Any)
        .with_body(r#"{"diff":[],"hasMore":true}"#)
        .create();
    let mut library = Library::default();
    assert!(matches!(
        client(&server).sync(&album.pairing, &mut library),
        Err(Error::CursorDidNotAdvance)
    ));
}

#[test]
fn only_an_explicit_token_rejection_unpairs() {
    let album = Album::new();
    let mut library = Library::default();
    for (status, body, unpaired) in [
        (401, r#"{"error":"invalid token"}"#, true),
        (401, "<html>captive portal</html>", false),
        (403, r#"{"code":"CAST_PERMISSION_DENIED"}"#, false),
        (500, r#"{"code":"INTERNAL"}"#, false),
        (503, "", false),
    ] {
        let mut server = Server::new();
        server
            .mock("GET", "/cast/diff")
            .match_query(Matcher::Any)
            .with_status(status)
            .with_body(body)
            .create();
        let error = client(&server)
            .sync(&album.pairing, &mut library)
            .unwrap_err();
        assert_eq!(error.is_unpaired(), unpaired, "{status} {body}: {error}");
    }

    let unreachable = Client::new(BlockingTransport::new().unwrap(), "http://127.0.0.1:9");
    let mut unreachable = unreachable;
    let error = unreachable.sync(&album.pairing, &mut library).unwrap_err();
    assert!(matches!(error, Error::Transport(_)), "{error}");
    assert!(!error.is_unpaired());
    assert_eq!(library.cursor(), 0);
}

#[test]
fn downloads_and_decrypts_thumbnails_without_leaking_the_token() {
    let mut server = Server::new();
    let album = Album::new();
    let original = jpeg(64, 48);
    let (entry, encrypted) = album.file(7, 0, 5, &original);
    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::Any)
        .with_body(json!({ "diff": [entry], "hasMore": false }).to_string())
        .create();
    let signed = server
        .mock("GET", "/cast/files/thumbnail/v3/7")
        .match_header(TOKEN_HEADER, album.token.as_str())
        .with_body(json!({ "url": format!("{}/bucket/7?sig=abc", server.url()) }).to_string())
        .create();
    let object = server
        .mock("GET", "/bucket/7")
        .match_query(Matcher::UrlEncoded("sig".into(), "abc".into()))
        .match_header(TOKEN_HEADER, Matcher::Missing)
        .with_body(encrypted)
        .create();
    let mut client = client(&server);
    let mut library = Library::default();
    client.sync(&album.pairing, &mut library).unwrap();
    let photo = library.photo(7).unwrap().clone();
    assert_eq!(client.thumbnail(&album.pairing, &photo).unwrap(), original);
    signed.assert();
    object.assert();

    let rendered = render_jpeg(&original, &Panel::Spectra6In13_3.profile()).unwrap();
    assert_eq!(rendered.frame.bytes.len(), 960_000);
    assert_eq!((rendered.source_width, rendered.source_height), (64, 48));
}

#[test]
fn falls_back_to_the_legacy_redirect() {
    let mut server = Server::new();
    let album = Album::new();
    let (entry, encrypted) = album.file(8, 0, 5, b"legacy");
    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::Any)
        .with_body(json!({ "diff": [entry], "hasMore": false }).to_string())
        .create();
    server
        .mock("GET", "/cast/files/thumbnail/v3/8")
        .with_status(404)
        .create();
    server
        .mock("GET", "/cast/files/preview/8")
        .match_header(TOKEN_HEADER, album.token.as_str())
        .with_status(307)
        .with_header("location", &format!("{}/bucket/8", server.url()))
        .create();
    let object = server
        .mock("GET", "/bucket/8")
        .match_header(TOKEN_HEADER, Matcher::Missing)
        .with_body(encrypted)
        .create();
    let mut client = client(&server);
    let mut library = Library::default();
    client.sync(&album.pairing, &mut library).unwrap();
    let photo = library.photo(8).unwrap().clone();
    assert_eq!(client.thumbnail(&album.pairing, &photo).unwrap(), b"legacy");
    object.assert();
}

#[test]
fn storage_failures_are_transient() {
    let mut server = Server::new();
    let album = Album::new();
    let (entry, _) = album.file(9, 0, 5, b"x");
    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::Any)
        .with_body(json!({ "diff": [entry], "hasMore": false }).to_string())
        .create();
    server
        .mock("GET", "/cast/files/thumbnail/v3/9")
        .with_body(json!({ "url": format!("{}/bucket/9", server.url()) }).to_string())
        .create();
    server
        .mock("GET", "/bucket/9")
        .with_status(401)
        .with_body(r#"{"error":"expired"}"#)
        .create();
    let mut client = client(&server);
    let mut library = Library::default();
    client.sync(&album.pairing, &mut library).unwrap();
    let photo = library.photo(9).unwrap().clone();
    let error = client.thumbnail(&album.pairing, &photo).unwrap_err();
    assert!(matches!(error, Error::Status(401)), "{error}");
    assert!(!error.is_unpaired());
}

#[test]
fn reads_the_album_name() {
    let mut server = Server::new();
    let album = Album::new();
    let name = secretbox::encrypt(b"office", &album.key);
    server
        .mock("GET", "/cast/info")
        .match_header(TOKEN_HEADER, album.token.as_str())
        .with_body(
            json!({ "collection": {
                "id": 42,
                "encryptedName": b64::encode(&name.encrypted_data),
                "nameDecryptionNonce": b64::encode(name.nonce.as_bytes()),
                "owner": { "id": 1 },
            }})
            .to_string(),
        )
        .create();
    assert_eq!(
        client(&server).album_name(&album.pairing).unwrap(),
        "office"
    );
}

#[test]
fn end_to_end_slice_renders_a_picked_photo() {
    let mut server = Server::new();
    let album = Album::new();
    let mut entries = Vec::new();
    for id in 1..=3 {
        let (entry, encrypted) = album.file(id, 0, id, &jpeg(96, 128));
        server
            .mock("GET", format!("/cast/files/thumbnail/v3/{id}").as_str())
            .with_body(json!({ "url": format!("{}/bucket/{id}", server.url()) }).to_string())
            .create();
        server
            .mock("GET", format!("/bucket/{id}").as_str())
            .with_body(encrypted)
            .create();
        entries.push(entry);
    }
    server
        .mock("GET", "/cast/diff")
        .match_query(Matcher::Any)
        .with_body(json!({ "diff": entries, "hasMore": false }).to_string())
        .create();
    let mut client = client(&server);
    let mut library = Library::default();
    client.sync(&album.pairing, &mut library).unwrap();
    let profile = Panel::Spectra6In13_3.profile();
    let now = LocalTime::ist(1_795_000_000);
    let mut picker = Picker::new(5);
    let mut shown = Vec::new();
    for _ in 0..3 {
        let id = picker.next(&library, &now, profile.orientation()).unwrap();
        let photo = library.photo(id).unwrap().clone();
        let rendered =
            render_jpeg(&client.thumbnail(&album.pairing, &photo).unwrap(), &profile).unwrap();
        library.record_dimensions(id, rendered.source_width, rendered.source_height);
        assert_eq!(rendered.frame.bytes.len(), profile.frame_bytes());
        shown.push(id);
    }
    shown.sort_unstable();
    assert_eq!(shown, [1, 2, 3]);
    assert!(library.photos().all(|photo| photo.orientation().is_some()));
}

#[test]
fn renders_originals_without_leaking_the_token() {
    let case = OriginalCase::new("IMG_0007.JPG", &jpeg(600, 800), None);
    let shown = case.render(true).unwrap();
    assert_eq!(shown.source, Source::Original);
    assert!(shown.fallback.is_none());
    assert_eq!(
        (shown.rendered.source_width, shown.rendered.source_height),
        (600, 800)
    );
    assert_eq!(shown.rendered.frame.bytes.len(), 960_000);
    case.download.assert();
    case.thumbnail.expect(0).assert();
}

#[test]
fn falls_back_to_the_thumbnail_when_the_original_fails() {
    let image = jpeg(600, 800);
    let mut trailing = image.clone();
    trailing.resize(stream::ENCRYPTION_CHUNK_SIZE + 4096, 0);
    let chunk = stream::DECRYPTION_CHUNK_SIZE;
    for (name, original, tamper) in [
        ("progressive", encode(600, 800, true), None),
        ("not a jpeg", b"\0\0\0\x18ftypheic".to_vec(), None),
        ("tampered image", image.clone(), Some(300)),
        ("tampered trailer", trailing.clone(), Some(chunk + 100)),
        ("tampered chunk tag", trailing.clone(), Some(chunk)),
        ("truncated", image[..image.len() / 2].to_vec(), None),
    ] {
        let case = OriginalCase::new("IMG_0007.JPG", &original, tamper);
        let shown = case.render(true).unwrap();
        assert_eq!(shown.source, Source::Thumbnail, "{name}");
        assert!(shown.fallback.is_some(), "{name}");
        assert_eq!(
            (shown.rendered.source_width, shown.rendered.source_height),
            (96, 128),
            "{name}"
        );
        case.thumbnail.assert();
    }
    let intact = OriginalCase::new("IMG_0007.JPG", &trailing, None);
    assert_eq!(intact.render(true).unwrap().source, Source::Original);
}

#[test]
fn skips_originals_that_are_not_worth_fetching() {
    let mut cases = vec![("IMG_0007.PNG", true), ("IMG_0007.JPG", false)];
    if !cfg!(feature = "heic") {
        cases.push(("IMG_0007.HEIC", true));
    }
    for (title, originals) in cases {
        let case = OriginalCase::new(title, &jpeg(600, 800), None);
        let shown = case.render(originals).unwrap();
        assert_eq!(shown.source, Source::Thumbnail, "{title}");
        assert!(shown.fallback.is_none(), "{title}");
        case.download.expect(0).assert();
    }
}

#[test]
fn storage_and_token_failures_while_fetching_an_original() {
    let mut case = OriginalCase::new("IMG_0007.JPG", &jpeg(600, 800), None);
    case.download.remove();
    let revoked = case
        .server
        .mock("GET", "/cast/files/download/v3/7")
        .with_status(401)
        .with_body(r#"{"error":"invalid token"}"#)
        .create();
    assert!(case.render(true).unwrap_err().is_unpaired());
    revoked.remove();
    case.server
        .mock("GET", "/cast/files/download/v3/7")
        .with_status(503)
        .create();
    let shown = case.render(true).unwrap();
    assert_eq!(shown.source, Source::Thumbnail);
    assert!(matches!(shown.fallback, Some(Error::Status(503))));
}

#[cfg(feature = "heic")]
const HEIC: &[u8] = include_bytes!("fixtures/apple-grid-1024.heic");

#[cfg(feature = "heic")]
#[test]
fn renders_heic_originals() {
    let case = OriginalCase::new("IMG_0007.HEIC", HEIC, None);
    let shown = case.render(true).unwrap();
    assert_eq!(shown.source, Source::Original);
    assert!(shown.fallback.is_none());
    assert_eq!(
        (shown.rendered.source_width, shown.rendered.source_height),
        (1024, 1024)
    );
    assert_eq!(shown.rendered.frame.bytes.len(), 960_000);
    case.download.assert();
    case.thumbnail.expect(0).assert();
}

#[cfg(feature = "heic")]
#[test]
fn falls_back_to_the_thumbnail_when_the_heic_fails() {
    for (name, original) in [
        ("truncated", &HEIC[..HEIC.len() / 2]),
        ("not a heic", &jpeg(600, 800)[..]),
    ] {
        let case = OriginalCase::new("IMG_0007.HEIC", original, None);
        let shown = case.render(true).unwrap();
        assert_eq!(shown.source, Source::Thumbnail, "{name}");
        assert!(shown.fallback.is_some(), "{name}");
        case.download.assert();
        case.thumbnail.assert();
    }
}
