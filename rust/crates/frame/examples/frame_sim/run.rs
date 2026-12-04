use std::{
    error::Error,
    fs,
    io::BufRead,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Datelike, FixedOffset, Timelike};
use ente_frame::{
    Client, Controller, Frame, IST_UTC_OFFSET_MINUTES, PanelProfile, Press, Screen, Settings,
    Status, Wake,
    controller::{Clock, Display, Event, Network, PAIRING_KEY, PlatformError, Report, Storage},
};
use serde_json::{Map, Value};

use crate::{
    Options, endpoint, http::BlockingTransport, now, output_directory, state_path, write_frame,
    write_state,
};

const NETWORK: &str = "Simulated Wi-Fi";
const MIN_REAL_WAIT_SECONDS: f64 = 2.0;

enum Key {
    Press(Press),
    ToggleWifi,
    Quit,
}

struct Sim {
    profile: PanelProfile,
    out: PathBuf,
    drawn: usize,
    state: PathBuf,
    online: Arc<AtomicBool>,
    keys: Receiver<Key>,
    speed: f64,
    base_virtual: i64,
    base_real: Instant,
}

pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let out = output_directory(options)?;
    let state = state_path()?;
    let mut stored = read_object(&state)?;
    if let Some(saved) = stored.get("endpoint").and_then(Value::as_str)
        && saved != endpoint()
    {
        return Err("the saved pairing belongs to another endpoint; set ENTE_ENDPOINT or ENTE_FRAME_SIM_STATE".into());
    }
    stored.insert("endpoint".to_owned(), Value::String(endpoint()));
    write_state(&state, &Value::Object(stored))?;

    let (sender, keys) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let key = match line.trim() {
                "n" => Key::Press(Press::Short),
                "u" => Key::Press(Press::Long),
                "w" => Key::ToggleWifi,
                "q" => Key::Quit,
                _ => {
                    println!(
                        "keys: n = next photo, u = long press (unpair), w = toggle Wi-Fi, q = quit"
                    );
                    continue;
                }
            };
            if sender.send(key).is_err() {
                break;
            }
        }
    });

    let profile = options.profile();
    let sim = Sim {
        profile: profile.clone(),
        out,
        drawn: 0,
        state,
        online: Arc::new(AtomicBool::new(true)),
        keys,
        speed: options.speed.max(1.0),
        base_virtual: now(options)?.unix_seconds,
        base_real: Instant::now(),
    };
    println!(
        "Running the frame controller against {} at {}x speed; panel previews go to {}",
        endpoint(),
        sim.speed,
        sim.out.display()
    );
    println!(
        "Type n, u, w or q and press Return: next photo, long press (unpair), toggle Wi-Fi, quit."
    );
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos() as u64);
    let settings = Settings {
        profile,
        seed,
        utc_offset_minutes: IST_UTC_OFFSET_MINUTES,
        slot_delay_minutes: 0,
    };
    let client = Client::new(BlockingTransport::new()?, &endpoint());
    Controller::new(client, sim, settings).run()
}

fn read_object(path: &PathBuf) -> Result<Map<String, Value>, Box<dyn Error>> {
    if !path.exists() {
        return Ok(Map::new());
    }
    match serde_json::from_slice(&fs::read(path)?)? {
        Value::Object(object) => Ok(object),
        _ => Err("the sim state is not a JSON object".into()),
    }
}

impl Sim {
    fn stamp(&self) -> String {
        let Some(time) = FixedOffset::east_opt(IST_UTC_OFFSET_MINUTES * 60).and_then(|offset| {
            Some(DateTime::from_timestamp(self.now(), 0)?.with_timezone(&offset))
        }) else {
            return String::new();
        };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} IST",
            time.year(),
            time.month(),
            time.day(),
            time.hour(),
            time.minute(),
            time.second()
        )
    }

    fn jump(&mut self, virtual_now: i64) {
        self.base_virtual = virtual_now;
        self.base_real = Instant::now();
    }
}

impl Display for Sim {
    fn show(&mut self, frame: &Frame, screen: &Screen) -> Result<(), PlatformError> {
        self.drawn += 1;
        let label = match screen {
            Screen::Photo { id } => format!("photo-{id}"),
            Screen::Pairing { .. } => "pairing".to_owned(),
            Screen::Status { status } => match status {
                Status::WifiDown { .. } => "wifi-down".to_owned(),
                Status::Unreachable => "unreachable".to_owned(),
                Status::EmptyAlbum { .. } => "empty-album".to_owned(),
                Status::Unpaired => "unpaired".to_owned(),
            },
        };
        let path = self.out.join(format!("{:03}-{label}.png", self.drawn));
        write_frame(&path, &self.profile, frame)
            .map_err(|error| PlatformError::new(error.to_string()))?;
        println!("[{}] panel: {}", self.stamp(), path.display());
        Ok(())
    }
}

impl Network for Sim {
    fn connect(&mut self) -> Result<(), PlatformError> {
        if self.online.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(PlatformError::new("Wi-Fi is switched off in the simulator"))
        }
    }

    fn network_name(&self) -> String {
        NETWORK.to_owned()
    }
}

impl Storage for Sim {
    fn load(&mut self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        let stored =
            read_object(&self.state).map_err(|error| PlatformError::new(error.to_string()))?;
        stored
            .get(key)
            .map(serde_json::to_vec)
            .transpose()
            .map_err(PlatformError::new)
    }

    fn save(&mut self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        let value: Value = serde_json::from_slice(value).map_err(PlatformError::new)?;
        let mut stored =
            read_object(&self.state).map_err(|error| PlatformError::new(error.to_string()))?;
        stored.insert(key.to_owned(), value);
        if key == PAIRING_KEY {
            stored.insert("endpoint".to_owned(), Value::String(endpoint()));
        }
        write_state(&self.state, &Value::Object(stored))
            .map_err(|error| PlatformError::new(error.to_string()))
    }

    fn remove(&mut self, key: &str) -> Result<(), PlatformError> {
        let mut stored =
            read_object(&self.state).map_err(|error| PlatformError::new(error.to_string()))?;
        stored.remove(key);
        write_state(&self.state, &Value::Object(stored))
            .map_err(|error| PlatformError::new(error.to_string()))
    }
}

impl Clock for Sim {
    fn now(&self) -> i64 {
        self.base_virtual + self.base_real.elapsed().as_secs() as i64
    }

    fn wait_until(&mut self, deadline: i64) -> Wake {
        loop {
            let started_virtual = self.now();
            let remaining = deadline - started_virtual;
            if remaining <= 0 {
                return Wake::Deadline;
            }
            let remaining = remaining as f64;
            let real = (remaining / self.speed).max(remaining.min(MIN_REAL_WAIT_SECONDS));
            let started = Instant::now();
            let key = self.keys.recv_timeout(Duration::from_secs_f64(real));
            let waited = started.elapsed().as_secs_f64() * self.speed;
            let reached = (started_virtual + waited as i64).min(deadline);
            match key {
                Ok(Key::Press(press)) => {
                    self.jump(reached);
                    return Wake::Press(press);
                }
                Ok(Key::ToggleWifi) => {
                    self.jump(reached);
                    let online = !self.online.load(Ordering::Relaxed);
                    self.online.store(online, Ordering::Relaxed);
                    println!(
                        "[{}] Wi-Fi {}",
                        self.stamp(),
                        if online { "on" } else { "off" }
                    );
                }
                Ok(Key::Quit) => std::process::exit(0),
                Err(RecvTimeoutError::Timeout) => {
                    self.jump(deadline);
                    return Wake::Deadline;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    thread::sleep(Duration::from_secs_f64(real));
                    self.jump(deadline);
                    return Wake::Deadline;
                }
            }
        }
    }
}

impl Report for Sim {
    fn report(&mut self, event: &Event<'_>) {
        let line = match event {
            Event::Woke(Wake::Deadline | Wake::Started) | Event::Drawn(_) | Event::Saved { .. } => {
                return;
            }
            Event::Sleeping { until } => {
                format!("next step in {} min", (until - self.now()).max(0) / 60)
            }
            Event::Registered { code } => {
                format!("pairing code {code}: in Ente Photos open the album, Cast, Pair with PIN")
            }
            Event::Synced { summary, counts } => format!(
                "synced {} page(s): {} updated, {} removed; {} images, {} live photos, {} videos skipped",
                summary.pages,
                summary.upserted,
                summary.removed,
                counts.images,
                counts.live_photos,
                counts.videos
            ),
            Event::PhotoShown {
                id,
                source,
                width,
                height,
                loaded_in,
                rendered_in,
            } => format!(
                "file {id}: {source:?} {width}x{height}, loaded {} ms, rendered {} ms",
                loaded_in.as_millis(),
                rendered_in.as_millis()
            ),
            other => format!("{other:?}"),
        };
        println!("[{}] {line}", self.stamp());
    }
}
