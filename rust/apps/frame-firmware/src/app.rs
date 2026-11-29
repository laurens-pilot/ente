use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ente_frame::controller::{
    Clock, Display, Event, Network, PlatformError, Report, Storage, Unpairing,
};
use ente_frame::panel::Frame;
use ente_frame::{Press, Screen, Wake};
use log::{error, info, warn};

use crate::board::Board;
use crate::memory::Memory;
use crate::network::Wifi;
use crate::store::Store;

const BUTTON_POLL: Duration = Duration::from_millis(50);
const RELEASE_SETTLE: Duration = Duration::from_millis(300);

pub struct Hardware {
    board: Board,
    wifi: Wifi,
    store: Store,
    fetch_started: Option<Memory>,
}

impl Hardware {
    pub fn new(board: Board, wifi: Wifi, store: Store) -> Self {
        Self {
            board,
            wifi,
            store,
            fetch_started: None,
        }
    }
}

impl Display for Hardware {
    fn show(&mut self, frame: &Frame, screen: &Screen) -> Result<(), PlatformError> {
        let started = Instant::now();
        self.board
            .panel
            .show(&frame.bytes)
            .map_err(PlatformError::new)?;
        info!(
            "Panel shows {} after {} ms",
            describe(screen),
            started.elapsed().as_millis()
        );
        Ok(())
    }
}

impl Network for Hardware {
    fn connect(&mut self) -> Result<(), PlatformError> {
        self.wifi.connect().map_err(PlatformError::new)
    }

    fn network_name(&self) -> String {
        self.wifi.ssid().to_owned()
    }
}

impl Storage for Hardware {
    fn load(&mut self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        self.store.load(key).map_err(PlatformError::new)
    }

    fn save(&mut self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        self.store.save(key, value).map_err(PlatformError::new)
    }

    fn remove(&mut self, key: &str) -> Result<(), PlatformError> {
        self.store.remove(key).map_err(PlatformError::new)
    }
}

impl Clock for Hardware {
    fn now(&self) -> i64 {
        unix_now()
    }

    fn wait_until(&mut self, deadline: i64) -> Wake {
        loop {
            if self.board.any_button_pressed() {
                let pressed = Instant::now();
                let mut let_go: Option<Instant> = None;
                loop {
                    let_go = if self.board.any_button_pressed() {
                        None
                    } else {
                        let_go.or_else(|| Some(Instant::now()))
                    };
                    let released = let_go.is_some_and(|at| at.elapsed() >= RELEASE_SETTLE);
                    let held = let_go.map_or_else(|| pressed.elapsed(), |at| at - pressed);
                    if let Some(press) = Press::after(held, released) {
                        info!("Button held for {} ms", held.as_millis());
                        return Wake::Press(press);
                    }
                    if released {
                        break;
                    }
                    thread::sleep(BUTTON_POLL);
                }
            }
            if unix_now() >= deadline {
                return Wake::Deadline;
            }
            thread::sleep(BUTTON_POLL);
        }
    }
}

impl Report for Hardware {
    fn report(&mut self, event: &Event<'_>) {
        match event {
            Event::Woke(Wake::Press(Press::Short)) => info!("Button pressed: next photo"),
            Event::Woke(Wake::Press(Press::Long)) => warn!("Long press"),
            Event::Woke(_) => {}
            Event::Sleeping { until } => info!(
                "Next step in {} min, or press a button",
                (until - unix_now()).max(0) / 60
            ),
            Event::Restored { photos, screen } => info!(
                "Restored progress: {photos} photos, panel shows {}",
                screen.map_or("an unknown picture".to_owned(), describe)
            ),
            Event::PairingUnreadable(failure) => {
                warn!("The saved pairing is unreadable: {failure}")
            }
            Event::ProgressUnreadable(failure) => {
                warn!("The saved progress is unreadable, syncing afresh: {failure}")
            }
            Event::Registered { code } => info!("Pairing code {code}"),
            Event::RegisterFailed(failure) => {
                error!("Registering for a pairing code failed: {failure}")
            }
            Event::CodeExpired => info!("The pairing code expired; registering a new one"),
            Event::PollFailed(failure) => warn!("Checking the pairing failed: {failure}"),
            Event::Paired { collection_id } => info!("Paired with collection {collection_id}"),
            Event::Album { name } => info!("Showing album \"{name}\""),
            Event::AlbumNameFailed(failure) => warn!("Reading the album name failed: {failure}"),
            Event::Synced { summary, counts } => info!(
                "Synced {} page(s): {} updated, {} removed, {} images in the album; {}",
                summary.pages,
                summary.upserted,
                summary.removed,
                counts.images + counts.live_photos,
                Memory::now()
            ),
            Event::SyncFailed(failure) => {
                error!(
                    "Syncing failed, keeping the library as it was: {failure}; {}",
                    Memory::now()
                )
            }
            Event::Fetching { id } => {
                self.fetch_started = Some(Memory::now());
                info!("Fetching file {id}");
            }
            Event::PhotoShown {
                id,
                source,
                width,
                height,
                fetched_in,
                rendered_in,
            } => {
                let now = Memory::now();
                let peak = self.fetch_started.take().map_or(String::new(), |start| {
                    format!("; {}", now.peak_since(&start))
                });
                info!(
                    "File {id} {source:?} {width}x{height}: fetched in {} ms, rendered in {} ms{peak}; {now}",
                    fetched_in.as_millis(),
                    rendered_in.as_millis()
                );
            }
            Event::OriginalFailed { id, error } => {
                warn!("The original of file {id} could not be used, showing its thumbnail: {error}")
            }
            Event::PhotoSkipped { id, error } => {
                warn!("Skipping file {id}: {error}; {}", Memory::now())
            }
            Event::PhotoKept { id } => info!("Keeping file {id} on the panel"),
            Event::NothingShown => error!("No photo could be shown"),
            Event::AlbumEmpty => warn!("The album has no photos to show"),
            Event::TokenRejected { first_at } => warn!(
                "The cast token was rejected; first rejection {} s ago",
                unix_now() - first_at
            ),
            Event::Unpaired(Unpairing::LongPress) => warn!("Long press: unpairing"),
            Event::Unpaired(Unpairing::Revoked) => {
                warn!("The cast token was rejected twice; unpairing")
            }
            Event::Drawn(_) => {}
            Event::DrawFailed(failure) => error!("Drawing a screen failed: {failure}"),
            Event::DisplayFailed(failure) => error!("Updating the panel failed: {failure:#}"),
            Event::NetworkFailed(failure) => warn!("Wi-Fi is down: {failure:#}"),
            Event::Saved { key, bytes } => info!("Saved {key} ({bytes} B)"),
            Event::StorageFailed { key, error } => error!("Storing {key} failed: {error:#}"),
        }
    }
}

fn describe(screen: &Screen) -> String {
    match screen {
        Screen::Photo { id } => format!("file {id}"),
        Screen::Pairing { code } => format!("pairing code {code}"),
        Screen::Status { status } => format!("{status:?}"),
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}
