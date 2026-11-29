use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{
    Client, Counts, Error, Library, LocalTime, Pairing, PairingStatus, PanelProfile, Picker,
    ReceiverCredentials, Result, Source, Status, SyncSummary, pairing_screen, panel::Frame,
    record::crc32, status_screen, transport::Transport,
};

pub const PAIRING_KEY: &str = "pairing";
pub const PROGRESS_KEY: &str = "progress";

pub const POLL_INTERVAL_SECONDS: i64 = 3;
pub const REGISTER_RETRY_SECONDS: i64 = 10;
pub const UNPAIRED_CONFIRMATION_SECONDS: i64 = 3 * 60;
pub const UNPAIRED_RECHECK_SECONDS: i64 = 5 * 60;
pub const UNPAIRED_NOTICE_SECONDS: i64 = 30;
pub const RETRY_DELAYS_SECONDS: [i64; 5] = [60, 2 * 60, 5 * 60, 10 * 60, 30 * 60];
pub const UNREACHABLE_FAILURES: u32 = 3;
pub const UNREACHABLE_AFTER_SECONDS: i64 = 2 * 60;
pub const PICK_ATTEMPTS: usize = 3;
pub const LONG_PRESS: Duration = Duration::from_secs(5);
pub const DEBOUNCE: Duration = Duration::from_millis(60);

const PROGRESS_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Press {
    Short,
    Long,
}

impl Press {
    pub fn after(held: Duration, released: bool) -> Option<Self> {
        if held >= LONG_PRESS {
            Some(Self::Long)
        } else if released && held >= DEBOUNCE {
            Some(Self::Short)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wake {
    Started,
    Deadline,
    Press(Press),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Screen {
    Photo { id: i64 },
    Pairing { code: String },
    Status { status: Status },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unpairing {
    LongPress,
    Revoked,
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct PlatformError(pub Box<dyn std::error::Error + Send + Sync>);

impl PlatformError {
    pub fn new(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self(error.into())
    }
}

pub trait Display {
    fn show(&mut self, frame: &Frame, screen: &Screen) -> std::result::Result<(), PlatformError>;
}

pub trait Network {
    fn connect(&mut self) -> std::result::Result<(), PlatformError>;
    fn network_name(&self) -> String;
}

pub trait Storage {
    fn load(&mut self, key: &str) -> std::result::Result<Option<Vec<u8>>, PlatformError>;
    fn save(&mut self, key: &str, value: &[u8]) -> std::result::Result<(), PlatformError>;
    fn remove(&mut self, key: &str) -> std::result::Result<(), PlatformError>;
}

pub trait Clock {
    fn now(&self) -> i64;
    fn wait_until(&mut self, deadline: i64) -> Wake;
}

pub trait Report {
    fn report(&mut self, event: &Event<'_>);
}

pub trait Platform: Display + Network + Storage + Clock + Report {}

impl<P: Display + Network + Storage + Clock + Report> Platform for P {}

#[derive(Debug)]
pub enum Event<'a> {
    Woke(Wake),
    Restored {
        photos: usize,
        screen: Option<&'a Screen>,
    },
    PairingUnreadable(&'a Error),
    ProgressUnreadable(&'a Error),
    Registered {
        code: &'a str,
    },
    RegisterFailed(&'a Error),
    CodeExpired,
    PollFailed(&'a Error),
    Paired {
        collection_id: i64,
    },
    Album {
        name: &'a str,
    },
    AlbumNameFailed(&'a Error),
    Synced {
        summary: SyncSummary,
        counts: Counts,
    },
    SyncFailed(&'a Error),
    Fetching {
        id: i64,
    },
    PhotoShown {
        id: i64,
        source: Source,
        width: u32,
        height: u32,
        fetched_in: Duration,
        rendered_in: Duration,
    },
    OriginalFailed {
        id: i64,
        error: &'a Error,
    },
    PhotoSkipped {
        id: i64,
        error: &'a Error,
    },
    PhotoKept {
        id: i64,
    },
    NothingShown,
    AlbumEmpty,
    TokenRejected {
        first_at: i64,
    },
    Unpaired(Unpairing),
    Drawn(&'a Screen),
    DrawFailed(&'a Error),
    DisplayFailed(&'a PlatformError),
    NetworkFailed(&'a PlatformError),
    Saved {
        key: &'static str,
        bytes: usize,
    },
    StorageFailed {
        key: &'static str,
        error: &'a PlatformError,
    },
    Sleeping {
        until: i64,
    },
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub profile: PanelProfile,
    pub originals: bool,
    pub seed: u64,
    pub slot_delay_minutes: i64,
}

enum Mode {
    Unpaired,
    Pairing {
        code: String,
        receiver: ReceiverCredentials,
    },
    Paired {
        pairing: Pairing,
        album: Option<String>,
    },
}

#[derive(Clone, Copy, Debug)]
struct Outage {
    failures: u32,
    since: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Showing {
    id: i64,
    slot: i64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    version: u32,
    library: Library,
    picker: Picker,
    #[serde(default)]
    showing: Option<Showing>,
    #[serde(default)]
    screen: Option<Screen>,
    #[serde(default)]
    rejected_at: Option<i64>,
}

impl Progress {
    fn fresh(seed: u64) -> Self {
        Self {
            version: PROGRESS_VERSION,
            library: Library::default(),
            picker: Picker::new(seed),
            showing: None,
            screen: None,
            rejected_at: None,
        }
    }
}

enum Cycle {
    Shown,
    Empty,
}

enum Failure {
    Unpaired,
    Failed(Option<Error>),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        if error.is_unpaired() {
            Self::Unpaired
        } else {
            Self::Failed(Some(error))
        }
    }
}

pub struct Controller<T, P> {
    client: Client<T>,
    platform: P,
    settings: Settings,
    mode: Mode,
    progress: Progress,
    saved: Option<u32>,
    outage: Option<Outage>,
}

impl<T: Transport, P: Platform> Controller<T, P> {
    pub fn new(client: Client<T>, mut platform: P, settings: Settings) -> Self {
        let mode = match load_pairing(&mut platform) {
            Some(pairing) => Mode::Paired {
                pairing,
                album: None,
            },
            None => Mode::Unpaired,
        };
        let progress = load_progress(&mut platform, settings.seed);
        let saved = serde_json::to_vec(&progress)
            .ok()
            .map(|bytes| crc32(&bytes));
        Self {
            client,
            platform,
            settings,
            mode,
            progress,
            saved,
            outage: None,
        }
    }

    pub fn platform(&self) -> &P {
        &self.platform
    }

    pub fn platform_mut(&mut self) -> &mut P {
        &mut self.platform
    }

    pub fn library(&self) -> &Library {
        &self.progress.library
    }

    pub fn screen(&self) -> Option<&Screen> {
        self.progress.screen.as_ref()
    }

    pub fn is_paired(&self) -> bool {
        matches!(self.mode, Mode::Paired { .. })
    }

    pub fn forget_screen(&mut self) {
        self.progress.screen = None;
    }

    pub fn run(&mut self) -> ! {
        let mut wake = Wake::Started;
        loop {
            let deadline = self.step(wake);
            wake = self.platform.wait_until(deadline);
        }
    }

    pub fn step(&mut self, wake: Wake) -> i64 {
        self.platform.report(&Event::Woke(wake));
        let deadline = match (wake, &self.mode) {
            (Wake::Press(Press::Long), Mode::Paired { .. }) => self.unpair(Unpairing::LongPress),
            (_, Mode::Unpaired) => self.register(),
            (_, Mode::Pairing { .. }) => self.poll(),
            (_, Mode::Paired { .. }) => self.cycle(wake),
        };
        self.persist();
        self.platform.report(&Event::Sleeping { until: deadline });
        deadline
    }

    fn register(&mut self) -> i64 {
        let now = self.platform.now();
        if !self.online(now) {
            return now + REGISTER_RETRY_SECONDS;
        }
        let receiver = ReceiverCredentials::generate();
        match self.client.register(&receiver) {
            Ok(code) => {
                self.outage = None;
                self.platform.report(&Event::Registered { code: &code });
                self.present_pairing(&code);
                self.mode = Mode::Pairing { code, receiver };
                self.platform.now() + POLL_INTERVAL_SECONDS
            }
            Err(error) => {
                self.platform.report(&Event::RegisterFailed(&error));
                let now = self.platform.now();
                self.failed(now, Some(&error));
                now + REGISTER_RETRY_SECONDS
            }
        }
    }

    fn poll(&mut self) -> i64 {
        let Mode::Pairing { code, receiver } = &self.mode else {
            return self.platform.now();
        };
        let status = self.client.pairing_status(code, receiver);
        let code = code.clone();
        match status {
            Ok(PairingStatus::Waiting) => {
                self.outage = None;
                self.present_pairing(&code);
                self.platform.now() + POLL_INTERVAL_SECONDS
            }
            Ok(PairingStatus::Paired(pairing)) => {
                self.outage = None;
                self.platform.report(&Event::Paired {
                    collection_id: pairing.collection_id(),
                });
                self.save_pairing(&pairing);
                self.progress.rejected_at = None;
                self.mode = Mode::Paired {
                    pairing,
                    album: None,
                };
                self.platform.now()
            }
            Ok(PairingStatus::Expired) => {
                self.platform.report(&Event::CodeExpired);
                self.mode = Mode::Unpaired;
                self.platform.now()
            }
            Err(error) => {
                self.platform.report(&Event::PollFailed(&error));
                let now = self.platform.now();
                if self.online(now) {
                    self.failed(now, Some(&error));
                }
                self.platform.now() + POLL_INTERVAL_SECONDS
            }
        }
    }

    fn cycle(&mut self, wake: Wake) -> i64 {
        let now = self.platform.now();
        if wake == Wake::Started
            && let Some(id) = self.photo_for_slot(now)
        {
            self.platform.report(&Event::PhotoKept { id });
            return self.next_deadline(now);
        }
        if !self.online(now) {
            return self.retry_deadline(now);
        }
        let Mode::Paired { pairing, .. } = &self.mode else {
            return now;
        };
        let pairing = pairing.clone();
        let outcome = self.show_next_photo(&pairing, now);
        let now = self.platform.now();
        match outcome {
            Ok(Cycle::Shown) => {
                self.outage = None;
                self.next_deadline(now)
            }
            Ok(Cycle::Empty) => {
                self.outage = None;
                self.platform.report(&Event::AlbumEmpty);
                let album = self.album_name(&pairing);
                self.present_status(Status::EmptyAlbum { album });
                self.next_deadline(now)
            }
            Err(Failure::Unpaired) => self.rejected(now),
            Err(Failure::Failed(error)) => {
                self.failed(now, error.as_ref());
                self.retry_deadline(now)
            }
        }
    }

    fn show_next_photo(
        &mut self,
        pairing: &Pairing,
        started: i64,
    ) -> std::result::Result<Cycle, Failure> {
        let synced = self.client.sync(pairing, &mut self.progress.library);
        let summary =
            synced.inspect_err(|error| self.platform.report(&Event::SyncFailed(error)))?;
        self.progress.rejected_at = None;
        self.platform.report(&Event::Synced {
            summary,
            counts: self.progress.library.counts(),
        });
        let now = self.local_time(started);
        let orientation = self.settings.profile.orientation();
        let mut last_error = None;
        for _ in 0..PICK_ATTEMPTS {
            let Some(id) = self
                .progress
                .picker
                .next(&self.progress.library, &now, orientation)
            else {
                return Ok(Cycle::Empty);
            };
            if self.progress.screen == Some(Screen::Photo { id }) {
                self.platform.report(&Event::PhotoKept { id });
                self.progress.showing = Some(Showing {
                    id,
                    slot: now.current_slot(),
                });
                return Ok(Cycle::Shown);
            }
            let Some(photo) = self.progress.library.photo(id).cloned() else {
                continue;
            };
            self.platform.report(&Event::Fetching { id });
            let rendered = self.client.render_photo(
                pairing,
                &photo,
                &self.settings.profile,
                self.settings.originals,
            );
            match rendered {
                Ok(shown) => {
                    let (width, height) =
                        (shown.rendered.source_width, shown.rendered.source_height);
                    self.progress.library.record_dimensions(id, width, height);
                    if let Some(error) = &shown.fallback {
                        self.platform.report(&Event::OriginalFailed { id, error });
                    }
                    self.platform.report(&Event::PhotoShown {
                        id,
                        source: shown.source,
                        width,
                        height,
                        fetched_in: shown.fetched_in,
                        rendered_in: shown.rendered_in,
                    });
                    self.show(&shown.rendered.frame, Screen::Photo { id });
                    self.progress.showing = Some(Showing {
                        id,
                        slot: now.current_slot(),
                    });
                    return Ok(Cycle::Shown);
                }
                Err(error) if error.is_unpaired() => return Err(Failure::Unpaired),
                Err(error) => {
                    self.platform
                        .report(&Event::PhotoSkipped { id, error: &error });
                    last_error = Some(error);
                }
            }
        }
        self.platform.report(&Event::NothingShown);
        Err(Failure::Failed(last_error))
    }

    fn rejected(&mut self, now: i64) -> i64 {
        match self.progress.rejected_at {
            Some(first_at) if now - first_at >= UNPAIRED_CONFIRMATION_SECONDS => {
                return self.unpair(Unpairing::Revoked);
            }
            Some(first_at) => self.platform.report(&Event::TokenRejected { first_at }),
            None => {
                self.progress.rejected_at = Some(now);
                self.platform
                    .report(&Event::TokenRejected { first_at: now });
            }
        }
        self.next_deadline(now)
    }

    fn unpair(&mut self, reason: Unpairing) -> i64 {
        self.platform.report(&Event::Unpaired(reason));
        if let Err(error) = self.platform.remove(PAIRING_KEY) {
            self.platform.report(&Event::StorageFailed {
                key: PAIRING_KEY,
                error: &error,
            });
        }
        let screen = self.progress.screen.take();
        self.progress = Progress::fresh(self.settings.seed);
        self.progress.screen = screen;
        self.outage = None;
        self.mode = Mode::Unpaired;
        self.present_status(Status::Unpaired);
        self.platform.now() + UNPAIRED_NOTICE_SECONDS
    }

    fn photo_for_slot(&self, now: i64) -> Option<i64> {
        let showing = self.progress.showing?;
        (showing.slot == self.local_time(now).current_slot()
            && self.progress.screen == Some(Screen::Photo { id: showing.id }))
        .then_some(showing.id)
    }

    fn local_time(&self, unix_seconds: i64) -> LocalTime {
        LocalTime::ist(unix_seconds).with_slot_delay(self.settings.slot_delay_minutes)
    }

    fn next_deadline(&self, now: i64) -> i64 {
        let slot = self.local_time(now).next_slot();
        match self.progress.rejected_at {
            Some(_) => slot.min(now + UNPAIRED_RECHECK_SECONDS),
            None => slot,
        }
    }

    fn retry_deadline(&self, now: i64) -> i64 {
        let failures = self.outage.map_or(1, |outage| outage.failures.max(1));
        let index = usize::try_from(failures - 1)
            .unwrap_or(usize::MAX)
            .min(RETRY_DELAYS_SECONDS.len() - 1);
        self.next_deadline(now)
            .min(now + RETRY_DELAYS_SECONDS[index])
    }

    fn online(&mut self, now: i64) -> bool {
        match self.platform.connect() {
            Ok(()) => true,
            Err(error) => {
                self.platform.report(&Event::NetworkFailed(&error));
                self.note_failure(now);
                let network = self.platform.network_name();
                self.alert(Status::WifiDown { network });
                false
            }
        }
    }

    fn failed(&mut self, now: i64, error: Option<&Error>) {
        let outage = self.note_failure(now);
        if error.is_some_and(is_connectivity)
            && outage.failures >= UNREACHABLE_FAILURES
            && now - outage.since >= UNREACHABLE_AFTER_SECONDS
        {
            self.alert(Status::Unreachable);
        }
    }

    fn note_failure(&mut self, now: i64) -> Outage {
        let outage = self.outage.get_or_insert(Outage {
            failures: 0,
            since: now,
        });
        outage.failures += 1;
        *outage
    }

    fn album_name(&mut self, pairing: &Pairing) -> Option<String> {
        if let Mode::Paired {
            album: Some(name), ..
        } = &self.mode
        {
            return Some(name.clone());
        }
        match self.client.album_name(pairing) {
            Ok(name) => {
                self.platform.report(&Event::Album { name: &name });
                if let Mode::Paired { album, .. } = &mut self.mode {
                    *album = Some(name.clone());
                }
                Some(name)
            }
            Err(error) => {
                self.platform.report(&Event::AlbumNameFailed(&error));
                None
            }
        }
    }

    fn alert(&mut self, status: Status) {
        if !matches!(self.progress.screen, Some(Screen::Photo { .. })) {
            self.present_status(status);
        }
    }

    fn present_status(&mut self, status: Status) {
        let screen = Screen::Status {
            status: status.clone(),
        };
        self.present(screen, |profile| status_screen(profile, &status));
    }

    fn present_pairing(&mut self, code: &str) {
        let screen = Screen::Pairing {
            code: code.to_owned(),
        };
        self.present(screen, |profile| pairing_screen(profile, code));
    }

    fn present(&mut self, screen: Screen, draw: impl FnOnce(&PanelProfile) -> Result<Frame>) {
        if self.progress.screen.as_ref() == Some(&screen) {
            return;
        }
        match draw(&self.settings.profile) {
            Ok(frame) => self.show(&frame, screen),
            Err(error) => self.platform.report(&Event::DrawFailed(&error)),
        }
    }

    fn show(&mut self, frame: &Frame, screen: Screen) {
        match self.platform.show(frame, &screen) {
            Ok(()) => {
                self.platform.report(&Event::Drawn(&screen));
                self.progress.screen = Some(screen);
            }
            Err(error) => {
                self.platform.report(&Event::DisplayFailed(&error));
                self.progress.screen = None;
            }
        }
    }

    fn save_pairing(&mut self, pairing: &Pairing) {
        let saved = serde_json::to_vec(pairing)
            .map_err(PlatformError::new)
            .and_then(|bytes| self.platform.save(PAIRING_KEY, &bytes));
        if let Err(error) = saved {
            self.platform.report(&Event::StorageFailed {
                key: PAIRING_KEY,
                error: &error,
            });
        }
    }

    fn persist(&mut self) {
        let bytes = match serde_json::to_vec(&self.progress) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.platform.report(&Event::StorageFailed {
                    key: PROGRESS_KEY,
                    error: &PlatformError::new(error),
                });
                return;
            }
        };
        let checksum = crc32(&bytes);
        if self.saved == Some(checksum) {
            return;
        }
        match self.platform.save(PROGRESS_KEY, &bytes) {
            Ok(()) => {
                self.saved = Some(checksum);
                self.platform.report(&Event::Saved {
                    key: PROGRESS_KEY,
                    bytes: bytes.len(),
                });
            }
            Err(error) => self.platform.report(&Event::StorageFailed {
                key: PROGRESS_KEY,
                error: &error,
            }),
        }
    }
}

fn load_pairing(platform: &mut impl Platform) -> Option<Pairing> {
    let bytes = match platform.load(PAIRING_KEY) {
        Ok(bytes) => bytes?,
        Err(error) => {
            platform.report(&Event::StorageFailed {
                key: PAIRING_KEY,
                error: &error,
            });
            return None;
        }
    };
    serde_json::from_slice(&bytes)
        .map_err(Error::from)
        .inspect_err(|error| platform.report(&Event::PairingUnreadable(error)))
        .ok()
}

fn load_progress(platform: &mut impl Platform, seed: u64) -> Progress {
    let bytes = match platform.load(PROGRESS_KEY) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Progress::fresh(seed),
        Err(error) => {
            platform.report(&Event::StorageFailed {
                key: PROGRESS_KEY,
                error: &error,
            });
            return Progress::fresh(seed);
        }
    };
    match serde_json::from_slice::<Progress>(&bytes) {
        Ok(progress) if progress.version == PROGRESS_VERSION => {
            platform.report(&Event::Restored {
                photos: progress.library.len(),
                screen: progress.screen.as_ref(),
            });
            progress
        }
        Ok(_) => {
            platform.report(&Event::ProgressUnreadable(&Error::InvalidResponse(
                "unsupported progress version",
            )));
            Progress::fresh(seed)
        }
        Err(error) => {
            platform.report(&Event::ProgressUnreadable(&Error::from(error)));
            Progress::fresh(seed)
        }
    }
}

fn is_connectivity(error: &Error) -> bool {
    matches!(error, Error::Transport(_) | Error::Io(_) | Error::Status(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_need_a_debounced_release_or_a_long_hold() {
        assert_eq!(Press::after(Duration::from_millis(30), true), None);
        assert_eq!(
            Press::after(Duration::from_millis(60), true),
            Some(Press::Short)
        );
        assert_eq!(Press::after(Duration::from_secs(4), false), None);
        assert_eq!(
            Press::after(Duration::from_secs(5), false),
            Some(Press::Long)
        );
        assert_eq!(
            Press::after(Duration::from_secs(6), true),
            Some(Press::Long)
        );
    }
}
