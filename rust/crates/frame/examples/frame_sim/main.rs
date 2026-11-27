mod http;
mod run;

use std::{
    error::Error,
    fs::{self, File, OpenOptions, Permissions},
    io::{BufWriter, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ente_frame::{
    Client, DEFAULT_ENDPOINT, Library, LocalTime, Pairing, PairingStatus, Panel, PanelProfile,
    Photo, Picker, ReceiverCredentials, Rotation, Source, Status,
    image::{JpegError, Oriented, RowSource, decode_jpeg, decode_original, render_jpeg},
    pairing_screen,
    panel::Frame,
    status_screen,
    swatch::swatch,
};
use http::BlockingTransport;
use serde::{Deserialize, Serialize};

type Outcome = Result<(), Box<dyn Error>>;

const POLL_INTERVAL: Duration = Duration::from_secs(3);
const PICKS_PER_ORIGINAL: usize = 20;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pairing: Option<Pairing>,
    #[serde(default)]
    library: Library,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    picker: Option<Picker>,
}

struct Options {
    panel: Panel,
    rotation: Rotation,
    count: usize,
    original: bool,
    file: Option<PathBuf>,
    out: Option<PathBuf>,
    now: Option<i64>,
    code: String,
    speed: f64,
}

impl Options {
    fn profile(&self) -> PanelProfile {
        self.panel.profile().rotated(self.rotation)
    }

    fn stem(&self, name: &str) -> String {
        match self.rotation {
            Rotation::None => format!("{name}-{}", self.panel.id()),
            Rotation::Clockwise => format!("{name}-{}-landscape", self.panel.id()),
            Rotation::CounterClockwise => format!("{name}-{}-landscape-flipped", self.panel.id()),
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Outcome {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let options = parse_options(args)?;
    match command.as_str() {
        "pair" => pair(),
        "sync" => sync(&options),
        "render" => render(&options),
        "decode" => decode(&options),
        "swatch" => write_swatch(&options),
        "pairing-screen" => write_pairing_screen(&options),
        "status-screens" => write_status_screens(&options),
        "run" => run::run(&options),
        "unpair" => unpair(),
        _ => {
            eprintln!(
                "usage: frame_sim <pair|sync|render|decode|swatch|pairing-screen|status-screens|run|unpair> [--panel 13in3|7in3|4in26|2in9] [--landscape] [--rotation 0|90|270] [--count N] [--original] [--file JPEG] [--out DIR] [--date YYYY-MM-DD] [--code CODE] [--speed N]"
            );
            std::process::exit(2);
        }
    }
}

fn parse_options(mut args: impl Iterator<Item = String>) -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        panel: Panel::Spectra6In13_3,
        rotation: Rotation::None,
        count: 1,
        original: false,
        file: None,
        out: None,
        now: None,
        code: "K7Q2XM".to_owned(),
        speed: 1.0,
    };
    while let Some(flag) = args.next() {
        if flag == "--landscape" {
            options.rotation = Rotation::Clockwise;
            continue;
        }
        if flag == "--original" {
            options.original = true;
            continue;
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--panel" => options.panel = value.parse()?,
            "--rotation" => options.rotation = value.parse()?,
            "--count" => options.count = value.parse()?,
            "--out" => options.out = Some(PathBuf::from(value)),
            "--file" => options.file = Some(PathBuf::from(value)),
            "--date" => options.now = Some(noon_ist(&value)?),
            "--code" => options.code = value,
            "--speed" => options.speed = value.parse()?,
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    Ok(options)
}

fn noon_ist(date: &str) -> Result<i64, Box<dyn Error>> {
    let parts: Vec<&str> = date.split('-').collect();
    let [year, month, day] = parts[..] else {
        return Err("dates look like 2026-11-27".into());
    };
    let noon = chrono::NaiveDate::from_ymd_opt(year.parse()?, month.parse()?, day.parse()?)
        .and_then(|date| date.and_hms_opt(12, 0, 0))
        .ok_or("invalid date")?;
    Ok(noon.and_utc().timestamp() - i64::from(ente_frame::IST_UTC_OFFSET_MINUTES) * 60)
}

fn endpoint() -> String {
    std::env::var("ENTE_ENDPOINT").unwrap_or_else(|_| DEFAULT_ENDPOINT.to_owned())
}

fn client() -> Result<Client<BlockingTransport>, Box<dyn Error>> {
    Ok(Client::new(BlockingTransport::new()?, &endpoint()))
}

fn state_path() -> Result<PathBuf, Box<dyn Error>> {
    if let Ok(path) = std::env::var("ENTE_FRAME_SIM_STATE") {
        return Ok(PathBuf::from(path));
    }
    let home = dirs::home_dir().ok_or("no home directory")?;
    Ok(home.join(".config/ente/frame/sim-state.json"))
}

fn load() -> Result<State, Box<dyn Error>> {
    let path = state_path()?;
    if !path.exists() {
        return Ok(State::default());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn save(state: &State) -> Outcome {
    write_state(&state_path()?, state)
}

fn write_state(path: &Path, state: &impl Serialize) -> Outcome {
    let directory = path.parent().ok_or("state path has no parent")?;
    fs::create_dir_all(directory)?;
    fs::set_permissions(directory, Permissions::from_mode(0o700))?;
    let staging = path.with_extension("json.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&staging)?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec_pretty(state)?)?;
    file.sync_all()?;
    fs::rename(staging, path)?;
    Ok(())
}

fn write_status_screens(options: &Options) -> Outcome {
    let out = output_directory(options)?;
    let profile = options.profile();
    for (name, status) in [
        (
            "wifi-down",
            Status::WifiDown {
                network: "Ente Office".to_owned(),
            },
        ),
        ("unreachable", Status::Unreachable),
        (
            "empty-album",
            Status::EmptyAlbum {
                album: Some("Hackathon 2026".to_owned()),
            },
        ),
        ("unpaired", Status::Unpaired),
    ] {
        let started = Instant::now();
        let frame = status_screen(&profile, &status)?;
        let path = out.join(format!("{}.png", options.stem(name)));
        write_frame(&path, &profile, &frame)?;
        println!(
            "Wrote {} in {} ms",
            path.display(),
            started.elapsed().as_millis()
        );
    }
    Ok(())
}

fn paired(state: &State) -> Result<Pairing, Box<dyn Error>> {
    if state
        .endpoint
        .as_deref()
        .is_some_and(|saved| saved != endpoint())
    {
        return Err("the saved pairing belongs to another endpoint; run pair again".into());
    }
    state
        .pairing
        .clone()
        .ok_or_else(|| "not paired yet; run pair first".into())
}

fn pair() -> Outcome {
    let mut client = client()?;
    let receiver = ReceiverCredentials::generate();
    let mut code = client.register(&receiver)?;
    show_code(&code);
    loop {
        thread::sleep(POLL_INTERVAL);
        match client.pairing_status(&code, &receiver) {
            Ok(PairingStatus::Waiting) => {}
            Ok(PairingStatus::Paired(pairing)) => {
                let mut state = load()?;
                if state.library.collection_id() != Some(pairing.collection_id()) {
                    state.library = Library::default();
                    state.picker = None;
                }
                state.endpoint = Some(endpoint());
                state.pairing = Some(pairing.clone());
                save(&state)?;
                match client.album_name(&pairing) {
                    Ok(name) => println!("Paired with album \"{name}\"."),
                    Err(error) => println!("Paired. (Could not read the album name: {error})"),
                }
                return Ok(());
            }
            Ok(PairingStatus::Expired) => {
                println!("The code expired; registering a new one.");
                code = client.register(&receiver)?;
                show_code(&code);
            }
            Err(error) => eprintln!("Polling failed, retrying: {error}"),
        }
    }
}

fn show_code(code: &str) {
    let spaced: String = code.chars().flat_map(|c| [' ', c, ' ']).collect();
    let rule = "═".repeat(spaced.chars().count() + 4);
    println!();
    println!("    Pairing code");
    println!();
    println!("    ╔{rule}╗");
    println!("    ║  {spaced}  ║");
    println!("    ╚{rule}╝");
    println!();
    println!(
        "    In Ente Photos, open the album, choose Cast, pick \"Pair with PIN\" and enter the code."
    );
    println!(
        "    Waiting for the phone (checking every {} s)...",
        POLL_INTERVAL.as_secs()
    );
    println!();
}

fn unpair() -> Outcome {
    let path = state_path()?;
    if path.exists() {
        fs::remove_file(&path)?;
    }
    println!("Removed {}", path.display());
    Ok(())
}

fn now(options: &Options) -> Result<LocalTime, Box<dyn Error>> {
    let seconds = match options.now {
        Some(seconds) => seconds,
        None => i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?,
    };
    Ok(LocalTime::ist(seconds))
}

fn synced(
    client: &mut Client<BlockingTransport>,
    state: &mut State,
) -> Result<Pairing, Box<dyn Error>> {
    let pairing = paired(state)?;
    match client.sync(&pairing, &mut state.library) {
        Ok(summary) => {
            save(state)?;
            println!(
                "Synced {} page(s): {} added or updated, {} removed, {} skipped, {} unreadable.",
                summary.pages, summary.upserted, summary.removed, summary.skipped, summary.invalid
            );
            Ok(pairing)
        }
        Err(error) if error.is_unpaired() => {
            state.pairing = None;
            save(state)?;
            Err("the album owner revoked this frame; run pair again".into())
        }
        Err(error) => Err(error.into()),
    }
}

fn sync(options: &Options) -> Outcome {
    let mut client = client()?;
    let mut state = load()?;
    let pairing = synced(&mut client, &mut state)?;
    if let Ok(name) = client.album_name(&pairing) {
        println!("Album: {name}");
    }
    let counts = state.library.counts();
    let now = now(options)?;
    println!("Images:      {}", counts.images);
    println!("Live photos: {}", counts.live_photos);
    println!("Videos:      {} (skipped)", counts.videos);
    println!("Other:       {} (skipped)", counts.others);
    println!(
        "On this day: {} (same day ±3 days in earlier years)",
        state.library.on_this_day(&now).count()
    );
    println!(
        "Next slot:   in {} min",
        (now.next_slot() - now.unix_seconds) / 60
    );
    Ok(())
}

fn render(options: &Options) -> Outcome {
    let out = output_directory(options)?;
    let mut client = client()?;
    let mut state = load()?;
    let pairing = synced(&mut client, &mut state)?;
    let profile = options.profile();
    let now = now(options)?;
    let seed = state.picker.is_none().then(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64)
    });
    let mut picker = state
        .picker
        .take()
        .unwrap_or_else(|| Picker::new(seed.unwrap_or(0)));
    let mut index = 0;
    for _ in 0..options.count * PICKS_PER_ORIGINAL {
        if index == options.count {
            break;
        }
        let Some(id) = picker.next(&state.library, &now, profile.orientation()) else {
            println!("The album has no images to show.");
            break;
        };
        let Some(photo) = state.library.photo(id).cloned() else {
            continue;
        };
        if options.original && !photo.wants_original(&profile) {
            continue;
        }
        let stem = format!("{index:02}-{id}");
        index += 1;
        if options.original {
            if let Err(error) = compare(&mut client, &pairing, &photo, &profile, &out, &stem) {
                eprintln!("Skipping file {id}: {error}");
            }
            continue;
        }
        let jpeg = match client.thumbnail(&pairing, &photo) {
            Ok(jpeg) => jpeg,
            Err(error) => {
                eprintln!("Skipping file {id}: {error}");
                continue;
            }
        };
        let started = Instant::now();
        let rendered = match render_jpeg(&jpeg, &profile) {
            Ok(rendered) => rendered,
            Err(error) => {
                eprintln!("Skipping file {id}: {error}");
                continue;
            }
        };
        let elapsed = started.elapsed();
        state
            .library
            .record_dimensions(id, rendered.source_width, rendered.source_height);
        write_frame(
            &out.join(format!("{stem}-panel.png")),
            &profile,
            &rendered.frame,
        )?;
        fs::write(out.join(format!("{stem}.bin")), &rendered.frame.bytes)?;
        write_source(&out.join(format!("{stem}-source.png")), &jpeg)?;
        println!(
            "{stem}: {}x{} thumbnail{} -> {} in {} ms",
            rendered.source_width,
            rendered.source_height,
            if photo.is_on_this_day(&now) {
                " (on this day)"
            } else {
                ""
            },
            options.panel.id(),
            elapsed.as_millis()
        );
    }
    state.picker = Some(picker);
    save(&state)?;
    println!("Wrote previews to {}", out.display());
    Ok(())
}

fn decode(options: &Options) -> Outcome {
    let out = output_directory(options)?;
    let path = options.file.as_ref().ok_or("--file JPEG is required")?;
    let jpeg = fs::read(path)?;
    let profile = options.profile();
    let mut fastest = Duration::MAX;
    let mut canvas = None;
    for _ in 0..options.count.max(1) {
        let started = Instant::now();
        canvas = Some(decode_original(
            &mut &jpeg[..],
            profile.width,
            profile.height,
        )?);
        fastest = fastest.min(started.elapsed());
    }
    let mut canvas = canvas.ok_or("nothing was decoded")?;
    let started = Instant::now();
    let frame = ente_frame::image::render(&mut canvas, &profile)?;
    let rendered = started.elapsed();
    let (width, height) = canvas.source_size();
    let stem = options.stem("decoded");
    write_frame(&out.join(format!("{stem}.png")), &profile, &frame)?;
    println!(
        "{} B {width}x{height} JPEG -> {}x{} canvas: decode {} ms (fastest of {}), render {} ms",
        jpeg.len(),
        canvas.width(),
        canvas.height(),
        fastest.as_millis(),
        options.count.max(1),
        rendered.as_millis()
    );
    Ok(())
}

fn compare(
    client: &mut Client<BlockingTransport>,
    pairing: &Pairing,
    photo: &Photo,
    profile: &PanelProfile,
    out: &Path,
    stem: &str,
) -> Outcome {
    let thumbnail = client.render_photo(pairing, photo, profile, false)?;
    let original = client.render_photo(pairing, photo, profile, true)?;
    for (shown, name) in [(&thumbnail, "thumbnail"), (&original, "original")] {
        write_frame(
            &out.join(format!("{stem}-{name}-panel.png")),
            profile,
            &shown.rendered.frame,
        )?;
    }
    write_side_by_side(
        &out.join(format!("{stem}-compare.png")),
        profile,
        &thumbnail.rendered.frame,
        &original.rendered.frame,
    )?;
    let decode_only = if original.source == Source::Original {
        let jpeg = client.original(pairing, photo, |body| {
            let mut jpeg = Vec::new();
            body.read_to_end(&mut jpeg).map_err(JpegError::from)?;
            Ok(jpeg)
        })?;
        let started = Instant::now();
        decode_original(&mut &jpeg[..], profile.width, profile.height)?;
        format!(", decode alone {} ms", started.elapsed().as_millis())
    } else {
        String::new()
    };
    let size = photo
        .original
        .as_ref()
        .and_then(|original| original.size)
        .map_or("unknown size".to_owned(), |size| {
            format!("{} KiB", size / 1024)
        });
    println!(
        "{stem}: thumbnail {}x{} fetched {} ms, rendered {} ms | {:?} {}x{} ({size}) fetched and decoded {} ms{decode_only}, rendered {} ms{}",
        thumbnail.rendered.source_width,
        thumbnail.rendered.source_height,
        thumbnail.fetched_in.as_millis(),
        thumbnail.rendered_in.as_millis(),
        original.source,
        original.rendered.source_width,
        original.rendered.source_height,
        original.fetched_in.as_millis(),
        original.rendered_in.as_millis(),
        original
            .fallback
            .as_ref()
            .map_or(String::new(), |error| format!(" (fell back: {error})"))
    );
    Ok(())
}

fn write_side_by_side(path: &Path, profile: &PanelProfile, left: &Frame, right: &Frame) -> Outcome {
    const GAP: u32 = 16;
    let width = left.width + GAP + right.width;
    let height = left.height.max(right.height);
    let mut rgb = vec![255; width as usize * height as usize * 3];
    for (frame, offset) in [(left, 0), (right, left.width + GAP)] {
        for y in 0..frame.height {
            for x in 0..frame.width {
                let index = (y as usize * width as usize + (offset + x) as usize) * 3;
                rgb[index..index + 3].copy_from_slice(&profile.preview_rgb(frame.code(x, y)));
            }
        }
    }
    write_png(path, width, height, &rgb)
}

fn write_pairing_screen(options: &Options) -> Outcome {
    let out = output_directory(options)?;
    let profile = options.profile();
    let started = Instant::now();
    let frame = pairing_screen(&profile, &options.code)?;
    let elapsed = started.elapsed();
    let stem = options.stem("pairing");
    let path = out.join(format!("{stem}.png"));
    write_frame(&path, &profile, &frame)?;
    fs::write(out.join(format!("{stem}.bin")), &frame.bytes)?;
    println!(
        "Wrote {} ({}x{} canvas, {} ms)",
        path.display(),
        frame.width,
        frame.height,
        elapsed.as_millis()
    );
    Ok(())
}

fn write_swatch(options: &Options) -> Outcome {
    let out = output_directory(options)?;
    let profile = options.profile();
    let swatch = swatch(&profile)?;
    let stem = options.stem("swatch");
    write_frame(&out.join(format!("{stem}.png")), &profile, &swatch.frame)?;
    fs::write(out.join(format!("{stem}.bin")), &swatch.frame.bytes)?;
    println!("Palette ({}):", options.panel.id());
    for entry in profile.palette() {
        println!(
            "  {:?}: code {:#x}, L*a*b* ({}, {}, {}), preview #{}",
            entry.ink,
            entry.code,
            entry.lab.l,
            entry.lab.a,
            entry.lab.b,
            profile
                .preview_rgb(entry.code)
                .iter()
                .map(|channel| format!("{channel:02x}"))
                .collect::<String>()
        );
    }
    for (ink, rect) in &swatch.patches {
        println!(
            "  patch {ink:?}: x {} y {} w {} h {}",
            rect.x, rect.y, rect.width, rect.height
        );
    }
    println!("Wrote {}", out.join(format!("{stem}.png")).display());
    Ok(())
}

fn output_directory(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let out = options.out.clone().ok_or("--out DIR is required")?;
    fs::create_dir_all(&out)?;
    Ok(out)
}

fn write_frame(path: &Path, profile: &PanelProfile, frame: &Frame) -> Outcome {
    let mut rgb = Vec::with_capacity(frame.width as usize * frame.height as usize * 3);
    for y in 0..frame.height {
        for x in 0..frame.width {
            rgb.extend_from_slice(&profile.preview_rgb(frame.code(x, y)));
        }
    }
    write_png(path, frame.width, frame.height, &rgb)
}

fn write_source(path: &Path, jpeg: &[u8]) -> Outcome {
    let image = decode_jpeg(jpeg)?;
    let mut source = Oriented::new(&image);
    let (width, height) = (source.width(), source.height());
    let mut rgb = vec![0; width as usize * height as usize * 3];
    for (y, row) in rgb.chunks_exact_mut(width as usize * 3).enumerate() {
        source.read_row(y as u32, 0, row)?;
    }
    write_png(path, width, height, &rgb)
}

fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Outcome {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    Ok(())
}
