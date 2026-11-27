use std::{
    collections::BTreeMap,
    error::Error,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ente_core::{
    b64,
    crypto::{Key, blob, secretbox},
};
use jpeg_encoder::{ColorType, Encoder};
use mockito::{Matcher, Request, Server, ServerOpts};
use serde_json::{Value, json};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

const PORT: u16 = 8787;
const CODE: &str = "MOCK42";
const COLLECTION_ID: i64 = 4242;
const THUMBNAIL_SIDE: usize = 720;
const MICROS_PER_DAY: i64 = 86_400_000_000;

type Thumbnail = (Vec<u8>, Option<(u32, u32)>);

#[derive(Default)]
struct Pairing {
    keys: Option<(String, String)>,
    polls: usize,
    token: Option<String>,
}

struct File {
    entry: Value,
    thumbnail: Vec<u8>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let photos: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let collection_key = Key::generate();
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros())?;
    let mut thumbnails: Vec<Thumbnail> = Vec::new();
    for path in &photos {
        thumbnails.push((thumbnail_of(&std::fs::read(path)?)?, None));
    }
    thumbnails.push((synthetic(960, 720, bars)?, Some((4032, 3024))));
    thumbnails.push((synthetic(540, 720, portrait)?, Some((3024, 4032))));
    thumbnails.push((synthetic(720, 720, ramps)?, None));
    let mut files = Vec::new();
    for (index, (thumbnail, dimensions)) in thumbnails.into_iter().enumerate() {
        let id = 1000 + index as i64;
        let creation = if index == 1 {
            now - 365 * MICROS_PER_DAY
        } else {
            now - (30 + 40 * index as i64) * MICROS_PER_DAY
        };
        files.push(encode(
            &collection_key,
            id,
            0,
            creation,
            10 + index as i64,
            dimensions,
            &thumbnail,
        )?);
    }
    files.push(encode(&collection_key, 2000, 1, now, 50, None, b"video")?);
    let split = files.len().div_ceil(2);
    let first_cursor = files[..split]
        .iter()
        .filter_map(|file| file.entry["updationTime"].as_i64())
        .max()
        .unwrap_or(0);
    let mut later: Vec<Value> = files[split..]
        .iter()
        .map(|file| file.entry.clone())
        .collect();
    later.push(json!({
        "id": 3000, "ownerID": 1, "collectionID": COLLECTION_ID, "encryptedKey": "",
        "keyDecryptionNonce": "", "file": { "decryptionHeader": "" },
        "thumbnail": { "decryptionHeader": "" },
        "metadata": { "encryptedData": "-", "decryptionHeader": "" },
        "isDeleted": true, "updationTime": 60,
    }));
    let pages = BTreeMap::from([
        (
            0i64,
            json!({ "diff": files[..split].iter().map(|file| file.entry.clone()).collect::<Vec<_>>(), "hasMore": true }),
        ),
        (first_cursor, json!({ "diff": later, "hasMore": false })),
    ]);
    let objects: BTreeMap<i64, Vec<u8>> = files
        .iter()
        .filter_map(|file| Some((file.entry["id"].as_i64()?, file.thumbnail.clone())))
        .collect();

    let mut server = Server::new_with_opts(ServerOpts {
        host: "127.0.0.1",
        port: PORT,
        assert_on_drop: false,
    });
    let base = server.url();
    let pairing = Arc::new(Mutex::new(Pairing::default()));

    let captured = pairing.clone();
    server
        .mock("POST", "/cast/device-info")
        .with_body_from_request(move |request| {
            let body: Value = request
                .body()
                .ok()
                .and_then(|body| serde_json::from_slice(body).ok())
                .unwrap_or_default();
            let mut pairing = lock(&captured);
            pairing.keys = Some((
                body["publicKey"].as_str().unwrap_or_default().to_owned(),
                body["pqPublicKey"].as_str().unwrap_or_default().to_owned(),
            ));
            pairing.polls = 0;
            json!({ "deviceCode": CODE }).to_string().into_bytes()
        })
        .create();

    let polled = pairing.clone();
    let key = b64::encode(collection_key.as_bytes());
    server
        .mock("GET", format!("/cast/cast-data/{CODE}").as_str())
        .with_body_from_request(move |_| {
            let mut pairing = lock(&polled);
            pairing.polls += 1;
            let Some((public_key, pq_public_key)) = pairing.keys.clone() else {
                return json!({ "encCastData": null }).to_string().into_bytes();
            };
            if pairing.polls < 3 {
                return json!({ "encCastData": null }).to_string().into_bytes();
            }
            match ente_cast::prepare_payload(&public_key, Some(&pq_public_key), COLLECTION_ID, &key)
            {
                Ok(prepared) => {
                    pairing.token = Some(prepared.cast_token);
                    json!({ "encCastData": prepared.encrypted_payload })
                        .to_string()
                        .into_bytes()
                }
                Err(_) => json!({ "encCastData": null }).to_string().into_bytes(),
            }
        })
        .create();

    let authorised = |pairing: &Arc<Mutex<Pairing>>, expected: bool| {
        let pairing = pairing.clone();
        move |request: &Request| {
            if matches!(
                request.path(),
                "/cast/device-info" | "/cast/cast-data/MOCK42"
            ) {
                return false;
            }
            let token = lock(&pairing).token.clone();
            let presented = request
                .header("x-cast-access-token")
                .first()
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            (token.is_some() && presented == token) == expected
        }
    };

    server
        .mock("GET", Matcher::Regex("^/cast/".into()))
        .match_request(authorised(&pairing, false))
        .with_status(401)
        .with_body(r#"{"error":"invalid token"}"#)
        .create();

    let name = secretbox::encrypt(b"office (mock)", &collection_key);
    server
        .mock("GET", "/cast/info")
        .match_request(authorised(&pairing, true))
        .with_body(
            json!({ "collection": {
                "id": COLLECTION_ID,
                "encryptedName": b64::encode(&name.encrypted_data),
                "nameDecryptionNonce": b64::encode(name.nonce.as_bytes()),
            }})
            .to_string(),
        )
        .create();

    let served = pages;
    server
        .mock("GET", Matcher::Regex("^/cast/diff".into()))
        .match_request(authorised(&pairing, true))
        .with_body_from_request(move |request| {
            let since = query_value(request.path_and_query(), "sinceTime").unwrap_or(0);
            served
                .get(&since)
                .cloned()
                .unwrap_or_else(|| json!({ "diff": null, "hasMore": false }))
                .to_string()
                .into_bytes()
        })
        .create();

    let object_base = base.clone();
    server
        .mock(
            "GET",
            Matcher::Regex(r"^/cast/files/thumbnail/v3/\d+$".into()),
        )
        .match_request(authorised(&pairing, true))
        .with_body_from_request(move |request| {
            let id = request.path().rsplit('/').next().unwrap_or_default();
            json!({ "url": format!("{object_base}/objects/{id}") })
                .to_string()
                .into_bytes()
        })
        .create();

    let stored = objects;
    server
        .mock("GET", Matcher::Regex(r"^/objects/\d+$".into()))
        .match_header("x-cast-access-token", Matcher::Missing)
        .with_body_from_request(move |request| {
            request
                .path()
                .rsplit('/')
                .next()
                .and_then(|id| id.parse().ok())
                .and_then(|id: i64| stored.get(&id).cloned())
                .unwrap_or_default()
        })
        .create();

    println!("Mock Museum listening on {base}");
    println!("Pairing code {CODE} is claimed automatically after a few polls.");
    println!(
        "Serving {} files ({} photos from disk). Press Ctrl-C to stop.",
        files.len(),
        photos.len()
    );
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

fn lock(pairing: &Arc<Mutex<Pairing>>) -> std::sync::MutexGuard<'_, Pairing> {
    pairing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn query_value(path_and_query: &str, name: &str) -> Option<i64> {
    let (_, query) = path_and_query.split_once('?')?;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| value.parse().ok())
}

fn encode(
    collection_key: &Key,
    id: i64,
    file_type: i64,
    creation_time: i64,
    updation_time: i64,
    dimensions: Option<(u32, u32)>,
    thumbnail: &[u8],
) -> Result<File, Box<dyn Error>> {
    let file_key = Key::generate();
    let encrypted_key = secretbox::encrypt(file_key.as_bytes(), collection_key);
    let metadata = blob::encrypt(
        json!({ "fileType": file_type, "creationTime": creation_time, "title": format!("mock-{id}.jpg") })
            .to_string()
            .as_bytes(),
        &file_key,
    )?;
    let encrypted_thumbnail = blob::encrypt(thumbnail, &file_key)?;
    let mut entry = json!({
        "id": id,
        "ownerID": 1,
        "collectionID": COLLECTION_ID,
        "encryptedKey": b64::encode(&encrypted_key.encrypted_data),
        "keyDecryptionNonce": b64::encode(encrypted_key.nonce.as_bytes()),
        "file": { "decryptionHeader": b64::encode(&[0; 24]) },
        "thumbnail": { "decryptionHeader": b64::encode(encrypted_thumbnail.decryption_header.as_bytes()) },
        "metadata": {
            "encryptedData": b64::encode(&metadata.encrypted_data),
            "decryptionHeader": b64::encode(metadata.decryption_header.as_bytes()),
        },
        "isDeleted": false,
        "updationTime": updation_time,
    });
    if let Some((w, h)) = dimensions {
        let public = blob::encrypt(json!({ "w": w, "h": h }).to_string().as_bytes(), &file_key)?;
        entry["pubMagicMetadata"] = json!({
            "version": 1, "count": 2,
            "data": b64::encode(&public.encrypted_data),
            "header": b64::encode(public.decryption_header.as_bytes()),
        });
    }
    Ok(File {
        entry,
        thumbnail: encrypted_thumbnail.encrypted_data,
    })
}

fn thumbnail_of(jpeg: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut decoder = JpegDecoder::new_with_options(
        ZCursor::new(jpeg),
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB),
    );
    let rgb = decoder.decode()?;
    let info = decoder.info().ok_or("missing JPEG info")?;
    let (width, height) = (usize::from(info.width), usize::from(info.height));
    let factor = width.max(height).div_ceil(THUMBNAIL_SIDE).max(1);
    let (out_width, out_height) = (width / factor, height / factor);
    let mut out = Vec::with_capacity(out_width * out_height * 3);
    for y in 0..out_height {
        for x in 0..out_width {
            for channel in 0..3 {
                let mut sum = 0usize;
                for dy in 0..factor {
                    for dx in 0..factor {
                        sum += usize::from(
                            rgb[((y * factor + dy) * width + x * factor + dx) * 3 + channel],
                        );
                    }
                }
                out.push((sum / (factor * factor)) as u8);
            }
        }
    }
    jpeg_bytes(&out, out_width as u16, out_height as u16)
}

fn synthetic(
    width: u16,
    height: u16,
    pixel: fn(f32, f32) -> [u8; 3],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut rgb = Vec::with_capacity(usize::from(width) * usize::from(height) * 3);
    for y in 0..height {
        for x in 0..width {
            rgb.extend_from_slice(&pixel(
                f32::from(x) / f32::from(width),
                f32::from(y) / f32::from(height),
            ));
        }
    }
    jpeg_bytes(&rgb, width, height)
}

fn jpeg_bytes(rgb: &[u8], width: u16, height: u16) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 50).encode(rgb, width, height, ColorType::Rgb)?;
    Ok(bytes)
}

fn bars(x: f32, y: f32) -> [u8; 3] {
    let bars: [[u8; 3]; 8] = [
        [255, 255, 255],
        [255, 230, 0],
        [0, 200, 230],
        [0, 190, 60],
        [230, 0, 200],
        [230, 30, 30],
        [30, 50, 220],
        [20, 20, 20],
    ];
    let bar = bars[((x * 8.0) as usize).min(7)];
    let shade = 1.0 - 0.6 * y;
    bar.map(|channel| (f32::from(channel) * shade) as u8)
}

fn portrait(x: f32, y: f32) -> [u8; 3] {
    let dx = x - 0.5;
    let dy = y - 0.4;
    if dx * dx + dy * dy * 0.6 < 0.06 {
        let light = 1.0 - (dx * dx + dy * dy) * 3.0;
        [
            (225.0 * light) as u8,
            (175.0 * light) as u8,
            (140.0 * light) as u8,
        ]
    } else {
        [
            (40.0 + 120.0 * y) as u8,
            (90.0 + 80.0 * x) as u8,
            (160.0 - 60.0 * y) as u8,
        ]
    }
}

fn ramps(x: f32, y: f32) -> [u8; 3] {
    let value = (x * 255.0) as u8;
    match (y * 4.0) as u32 {
        0 => [value; 3],
        1 => [value, 0, 0],
        2 => [0, value, 0],
        _ => [0, 0, value],
    }
}
