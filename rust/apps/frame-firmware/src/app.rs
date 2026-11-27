use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use ente_frame::image::Rendered;
use ente_frame::panel::Frame;
use ente_frame::{
    Client, Library, LocalTime, Pairing, PairingStatus, PanelProfile, Photo, Picker,
    ReceiverCredentials, pairing_screen,
};
use esp_idf_svc::wifi::{BlockingWifi, EspWifi};
use log::{error, info, warn};

use crate::board::Board;
use crate::memory::Memory;
use crate::network;
use crate::store::Store;
use crate::transport::EspTransport;

const POLL_INTERVAL: Duration = Duration::from_secs(3);
const REGISTER_RETRY: Duration = Duration::from_secs(10);
const BUTTON_POLL: Duration = Duration::from_millis(50);
const DEBOUNCE: Duration = Duration::from_millis(60);
const LONG_PRESS: Duration = Duration::from_secs(5);
const UNPAIRED_CONFIRMATION: Duration = Duration::from_secs(3 * 60);
const UNPAIRED_RECHECK_SECONDS: i64 = 5 * 60;
const PICK_ATTEMPTS: usize = 3;

enum Wake {
    Deadline,
    NextPhoto,
    Unpair,
}

pub struct App {
    board: Board,
    profile: PanelProfile,
    client: Client<EspTransport>,
    store: Store,
    wifi: BlockingWifi<EspWifi<'static>>,
    library: Library,
    picker: Picker,
    first_unpaired: Option<Instant>,
}

impl App {
    pub fn new(
        board: Board,
        profile: PanelProfile,
        client: Client<EspTransport>,
        store: Store,
        wifi: BlockingWifi<EspWifi<'static>>,
    ) -> Self {
        Self {
            board,
            profile,
            client,
            store,
            wifi,
            library: Library::default(),
            picker: Picker::new(random_seed()),
            first_unpaired: None,
        }
    }

    pub fn run(&mut self) -> ! {
        loop {
            let pairing = match self.store.pairing() {
                Ok(Some(pairing)) => {
                    info!("Loaded the saved pairing");
                    pairing
                }
                Ok(None) => self.pair(),
                Err(failure) => {
                    warn!("The saved pairing is unreadable: {failure:#}");
                    self.pair()
                }
            };
            self.show_photos(&pairing);
            if let Err(failure) = self.store.forget() {
                error!("Forgetting the pairing failed: {failure:#}");
            }
            self.library = Library::default();
            self.picker = Picker::new(random_seed());
            self.first_unpaired = None;
        }
    }

    fn pair(&mut self) -> Pairing {
        loop {
            self.stay_online();
            let receiver = ReceiverCredentials::generate();
            let code = match self.client.register(&receiver) {
                Ok(code) => code,
                Err(failure) => {
                    error!("Registering for a pairing code failed: {failure}");
                    thread::sleep(REGISTER_RETRY);
                    continue;
                }
            };
            info!("Pairing code {code}");
            self.draw_pairing_screen(&code);
            if let Some(pairing) = self.await_pairing(&code, &receiver) {
                info!("Paired with collection {}", pairing.collection_id());
                if let Err(failure) = self.store.save(&pairing) {
                    error!("Saving the pairing failed: {failure:#}");
                }
                return pairing;
            }
        }
    }

    fn await_pairing(&mut self, code: &str, receiver: &ReceiverCredentials) -> Option<Pairing> {
        loop {
            thread::sleep(POLL_INTERVAL);
            match self.client.pairing_status(code, receiver) {
                Ok(PairingStatus::Waiting) => {}
                Ok(PairingStatus::Paired(pairing)) => return Some(pairing),
                Ok(PairingStatus::Expired) => {
                    info!("Pairing code {code} expired; registering a new one");
                    return None;
                }
                Err(failure) => {
                    warn!("Checking the pairing failed: {failure}");
                    self.stay_online();
                }
            }
        }
    }

    fn draw_pairing_screen(&mut self, code: &str) {
        let started = Instant::now();
        let frame = match pairing_screen(&self.profile, code) {
            Ok(frame) => frame,
            Err(failure) => {
                error!("Drawing the pairing screen failed: {failure}");
                return;
            }
        };
        info!(
            "Pairing screen drawn in {} ms",
            started.elapsed().as_millis()
        );
        self.show(&frame);
    }

    fn show_photos(&mut self, pairing: &Pairing) {
        info!(
            "Original JPEGs are {}",
            if originals_enabled() {
                "enabled"
            } else {
                "disabled"
            }
        );
        match self.client.album_name(pairing) {
            Ok(name) => info!("Showing album \"{name}\""),
            Err(failure) => warn!("Reading the album name failed: {failure}"),
        }
        loop {
            self.stay_online();
            let outcome = self.show_next_photo(pairing);
            let mut deadline = LocalTime::ist(unix_now()).next_slot();
            match outcome {
                Ok(()) => self.first_unpaired = None,
                Err(failure) if is_unpaired(&failure) => {
                    match self.first_unpaired {
                        Some(first) if first.elapsed() >= UNPAIRED_CONFIRMATION => {
                            warn!("The cast token was rejected twice; unpairing");
                            return;
                        }
                        Some(_) => warn!("The cast token was rejected again"),
                        None => {
                            warn!("The cast token was rejected; checking again later");
                            self.first_unpaired = Some(Instant::now());
                        }
                    }
                    deadline = deadline.min(unix_now() + UNPAIRED_RECHECK_SECONDS);
                }
                Err(failure) => error!("Showing a photo failed: {failure:#}"),
            }
            info!(
                "Next photo in {} min, or press a button",
                (deadline - unix_now()).max(0) / 60
            );
            match self.wait(deadline) {
                Wake::Deadline => info!("Slot reached"),
                Wake::NextPhoto => info!("Button pressed: next photo"),
                Wake::Unpair => {
                    warn!("Long press: unpairing");
                    return;
                }
            }
        }
    }

    fn show_next_photo(&mut self, pairing: &Pairing) -> Result<()> {
        let started = Instant::now();
        let summary = self.client.sync(pairing, &mut self.library)?;
        let counts = self.library.counts();
        info!(
            "Synced {} page(s) in {} ms: {} updated, {} removed, {} images in the album",
            summary.pages,
            started.elapsed().as_millis(),
            summary.upserted,
            summary.removed,
            counts.images + counts.live_photos
        );
        let now = LocalTime::ist(unix_now());
        for _ in 0..PICK_ATTEMPTS {
            let Some(id) = self
                .picker
                .next(&self.library, &now, self.profile.orientation())
            else {
                bail!("The album has no photos to show");
            };
            let Some(photo) = self.library.photo(id).cloned() else {
                continue;
            };
            match self.render(pairing, &photo) {
                Ok(rendered) => {
                    self.library.record_dimensions(
                        id,
                        rendered.source_width,
                        rendered.source_height,
                    );
                    self.show(&rendered.frame);
                    return Ok(());
                }
                Err(failure) if is_unpaired(&failure) => return Err(failure),
                Err(failure) => warn!("Skipping file {id}: {failure:#}"),
            }
        }
        bail!("No photo could be shown after {PICK_ATTEMPTS} attempts")
    }

    fn render(&mut self, pairing: &Pairing, photo: &Photo) -> Result<Rendered> {
        let start = Memory::now();
        let shown = self
            .client
            .render_photo(pairing, photo, &self.profile, originals_enabled())?;
        if let Some(failure) = &shown.fallback {
            warn!(
                "The original of file {} could not be used, showing its thumbnail: {failure}",
                photo.id
            );
        }
        info!(
            "File {} {:?} {}x{}: fetched in {} ms, rendered in {} ms; {}; {}",
            photo.id,
            shown.source,
            shown.rendered.source_width,
            shown.rendered.source_height,
            shown.fetched_in.as_millis(),
            shown.rendered_in.as_millis(),
            Memory::now().peak_since(&start),
            Memory::now()
        );
        Ok(shown.rendered)
    }

    fn show(&mut self, frame: &Frame) {
        if let Err(failure) = self.board.panel.show(&frame.bytes) {
            error!("Updating the panel failed: {failure:#}");
        }
    }

    fn wait(&self, deadline: i64) -> Wake {
        loop {
            if self.board.any_button_pressed() {
                let pressed = Instant::now();
                while self.board.any_button_pressed() {
                    if pressed.elapsed() >= LONG_PRESS {
                        return Wake::Unpair;
                    }
                    thread::sleep(BUTTON_POLL);
                }
                if pressed.elapsed() >= DEBOUNCE {
                    return Wake::NextPhoto;
                }
            }
            if unix_now() >= deadline {
                return Wake::Deadline;
            }
            thread::sleep(BUTTON_POLL);
        }
    }

    fn stay_online(&mut self) {
        if let Err(failure) = network::reconnect(&mut self.wifi) {
            warn!("Wi-Fi reconnect failed: {failure:#}");
        }
    }
}

fn originals_enabled() -> bool {
    option_env!("FRAME_ORIGINALS") == Some("1")
}

fn is_unpaired(failure: &anyhow::Error) -> bool {
    failure
        .downcast_ref::<ente_frame::Error>()
        .is_some_and(ente_frame::Error::is_unpaired)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}

fn random_seed() -> u64 {
    let bytes: [u8; 8] = ente_core::crypto::random_bytes(8)
        .try_into()
        .unwrap_or_default();
    u64::from_le_bytes(bytes)
}
