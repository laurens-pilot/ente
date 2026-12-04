#![cfg(test)]

#[path = "support/museum.rs"]
mod museum;

use std::collections::{BTreeMap, VecDeque};

use chrono::{FixedOffset, TimeZone};
use ente_frame::{
    Client, Controller, Frame, IST_UTC_OFFSET_MINUTES, Panel, PanelProfile, Press, Screen,
    Settings, Status, Wake,
    controller::{
        Clock, Display, Event, Network, PAIRING_KEY, PROGRESS_KEY, PlatformError, Report, Storage,
    },
};
use museum::{Museum, MuseumTransport, Upload, jpeg};

const NETWORK: &str = "Office Wi-Fi";

fn small_panel() -> PanelProfile {
    PanelProfile::new(128, 296, Panel::Spectra6In7_3.profile().palette().to_vec())
}

fn at(day: u32, hour: u32, minute: u32) -> i64 {
    FixedOffset::east_opt(IST_UTC_OFFSET_MINUTES * 60)
        .unwrap()
        .with_ymd_and_hms(2026, 11, day, hour, minute, 0)
        .unwrap()
        .timestamp()
}

#[derive(Default)]
struct Device {
    now: i64,
    presses: VecDeque<(i64, Press)>,
    drawn: Vec<(i64, Screen)>,
    events: Vec<String>,
    store: BTreeMap<String, Vec<u8>>,
    wifi_down: bool,
    clock_unset: bool,
}

impl Device {
    fn at(now: i64) -> Self {
        Self {
            now,
            ..Self::default()
        }
    }
}

impl Display for Device {
    fn show(&mut self, frame: &Frame, screen: &Screen) -> Result<(), PlatformError> {
        assert!(!frame.bytes.is_empty());
        self.drawn.push((self.now, screen.clone()));
        Ok(())
    }
}

impl Network for Device {
    fn connect(&mut self) -> Result<(), PlatformError> {
        if self.wifi_down {
            return Err(PlatformError::new("no access point in range"));
        }
        self.clock_unset = false;
        Ok(())
    }

    fn network_name(&self) -> String {
        NETWORK.to_owned()
    }
}

impl Storage for Device {
    fn load(&mut self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        Ok(self.store.get(key).cloned())
    }

    fn save(&mut self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        self.store.insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Result<(), PlatformError> {
        self.store.remove(key);
        Ok(())
    }
}

impl Clock for Device {
    fn now(&self) -> i64 {
        if self.clock_unset { 0 } else { self.now }
    }

    fn wait_until(&mut self, deadline: i64) -> Wake {
        match self.presses.front() {
            Some(&(at, press)) if at <= deadline => {
                self.presses.pop_front();
                self.now = self.now.max(at);
                Wake::Press(press)
            }
            _ => {
                self.now = self.now.max(deadline);
                Wake::Deadline
            }
        }
    }
}

impl Report for Device {
    fn report(&mut self, event: &Event<'_>) {
        self.events.push(format!("{event:?}"));
    }
}

struct Harness {
    controller: Controller<MuseumTransport, Device>,
    wake: Wake,
    pending: Option<i64>,
}

impl Harness {
    fn boot(museum: &Museum, device: Device) -> Self {
        Self::boot_with(museum, device, small_panel())
    }

    fn boot_with(museum: &Museum, device: Device, profile: PanelProfile) -> Self {
        let settings = Settings {
            profile,
            seed: 7,
            utc_offset_minutes: IST_UTC_OFFSET_MINUTES,
            slot_delay_minutes: 0,
        };
        Self::boot_with_settings(museum, device, settings)
    }

    fn boot_with_settings(museum: &Museum, device: Device, settings: Settings) -> Self {
        let client = Client::new(museum.transport(), "https://museum.test");
        Self {
            controller: Controller::new(client, device, settings),
            wake: Wake::Started,
            pending: None,
        }
    }

    fn paired(museum: &Museum) -> Self {
        let mut harness = Self::boot(museum, Device::at(at(27, 10, 0)));
        harness.run_until(at(27, 10, 1));
        assert!(harness.controller.is_paired());
        harness
    }

    fn reboot(self, museum: &Museum, now: i64) -> Self {
        let mut device = Device::at(now);
        device.store = self.device().store.clone();
        Self::boot(museum, device)
    }

    fn run_until(&mut self, until: i64) {
        for _ in 0..100_000 {
            let deadline = match self.pending.take() {
                Some(deadline) => deadline,
                None => self.controller.step(self.wake),
            };
            let device = self.controller.platform_mut();
            let next = device
                .presses
                .front()
                .map_or(deadline, |&(at, _)| at.min(deadline));
            if next > until {
                device.now = device.now.max(until);
                self.pending = Some(deadline);
                return;
            }
            self.wake = device.wait_until(deadline);
        }
        panic!("the controller never went to sleep");
    }

    fn press(&mut self, at: i64, press: Press) {
        self.controller
            .platform_mut()
            .presses
            .push_back((at, press));
    }

    fn device(&self) -> &Device {
        self.controller.platform()
    }

    fn device_mut(&mut self) -> &mut Device {
        self.controller.platform_mut()
    }

    fn screens(&self) -> Vec<Screen> {
        self.device()
            .drawn
            .iter()
            .map(|(_, screen)| screen.clone())
            .collect()
    }

    fn photos(&self) -> Vec<(i64, i64)> {
        self.device()
            .drawn
            .iter()
            .filter_map(|(time, screen)| match screen {
                Screen::Photo { id } => Some((*time, *id)),
                _ => None,
            })
            .collect()
    }

    fn events_containing(&self, needle: &str) -> usize {
        self.device()
            .events
            .iter()
            .filter(|event| event.contains(needle))
            .count()
    }
}

fn album(photos: i64) -> Museum {
    let museum = Museum::new("Office");
    for id in 1..=photos {
        museum.add_photo(id);
    }
    museum
}

fn pairing(code: &str) -> Screen {
    Screen::Pairing {
        code: code.to_owned(),
    }
}

fn status(status: Status) -> Screen {
    Screen::Status { status }
}

#[test]
fn first_pairing_shows_the_code_once_then_a_photo() {
    let museum = album(5);
    museum.state().codes.claim_after_polls = 20;
    let mut frame = Harness::boot(&museum, Device::at(at(27, 10, 0)));
    frame.run_until(at(27, 10, 2));
    let screens = frame.screens();
    assert_eq!(screens.len(), 2, "{screens:?}");
    assert_eq!(screens[0], pairing("CODE01"));
    assert!(matches!(screens[1], Screen::Photo { .. }));
    assert_eq!(frame.photos()[0].0, at(27, 10, 0) + 20 * 3);
    assert!(frame.device().store.contains_key(PAIRING_KEY));
    assert!(frame.device().store.contains_key(PROGRESS_KEY));
    assert_eq!(frame.controller.library().len(), 5);
    assert_eq!(museum.diff_requests(), [0, 20, 40]);
    assert_eq!(museum.state().codes.issued, 1);
}

#[test]
fn an_expired_code_is_replaced_by_a_new_one() {
    let museum = album(2);
    museum.state().codes.expire_first = 2;
    let mut frame = Harness::boot(&museum, Device::at(at(27, 10, 0)));
    frame.run_until(at(27, 10, 1));
    let screens = frame.screens();
    assert_eq!(
        screens[..3],
        [pairing("CODE01"), pairing("CODE02"), pairing("CODE03")]
    );
    assert!(matches!(screens[3], Screen::Photo { .. }));
    assert_eq!(screens.len(), 4);
    assert_eq!(frame.events_containing("CodeExpired"), 2);
}

#[test]
fn shows_a_new_photo_at_each_daily_slot() {
    let museum = album(6);
    let mut frame = Harness::paired(&museum);
    frame.run_until(at(29, 14, 30));
    let photos = frame.photos();
    let times: Vec<i64> = photos.iter().skip(1).map(|&(time, _)| time).collect();
    assert_eq!(
        times,
        [
            at(27, 14, 0),
            at(28, 2, 0),
            at(28, 14, 0),
            at(29, 2, 0),
            at(29, 14, 0)
        ]
    );
    let mut ids: Vec<i64> = photos.iter().map(|&(_, id)| id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6]);
    assert_eq!(frame.screens().len(), 7);
}

#[test]
fn each_frame_shifts_its_slots_by_its_own_delay() {
    let museum = album(3);
    let settings = Settings {
        profile: small_panel(),
        seed: 7,
        utc_offset_minutes: IST_UTC_OFFSET_MINUTES,
        slot_delay_minutes: 25,
    };
    let mut frame = Harness::boot_with_settings(&museum, Device::at(at(27, 10, 0)), settings);
    frame.run_until(at(28, 3, 0));
    let times: Vec<i64> = frame
        .photos()
        .iter()
        .skip(1)
        .map(|&(time, _)| time)
        .collect();
    assert_eq!(times, [at(27, 14, 25), at(28, 2, 25)]);
}

#[test]
fn a_short_press_shows_the_next_photo_and_a_long_press_unpairs() {
    let museum = album(4);
    let mut frame = Harness::paired(&museum);
    frame.press(at(27, 10, 30), Press::Short);
    frame.run_until(at(27, 10, 31));
    let photos = frame.photos();
    assert_eq!(photos.len(), 2);
    assert_eq!(photos[1].0, at(27, 10, 30));
    assert_ne!(photos[0].1, photos[1].1);

    museum.state().codes.claim_after_polls = 1000;
    frame.press(at(27, 11, 0), Press::Long);
    frame.run_until(at(27, 11, 5));
    let drawn = &frame.device().drawn;
    assert_eq!(
        drawn[drawn.len() - 2],
        (at(27, 11, 0), status(Status::Unpaired))
    );
    assert_eq!(
        drawn[drawn.len() - 1],
        (at(27, 11, 0) + 30, pairing("CODE02"))
    );
    assert!(!frame.controller.is_paired());
    assert!(!frame.device().store.contains_key(PAIRING_KEY));
    assert!(frame.controller.library().is_empty());
    assert_eq!(frame.events_containing("Unpaired(LongPress)"), 1);
}

#[test]
fn a_single_photo_is_not_redrawn() {
    let museum = album(1);
    let mut frame = Harness::paired(&museum);
    frame.press(at(27, 10, 30), Press::Short);
    frame.run_until(at(28, 3, 0));
    assert_eq!(frame.photos().len(), 1);
    assert!(frame.events_containing("PhotoKept { id: 1 }") >= 3);
}

#[test]
fn a_revoked_token_unpairs_only_on_a_second_strike_three_minutes_later() {
    let museum = album(4);
    let mut frame = Harness::paired(&museum);
    museum.state().revoked = true;
    frame.run_until(at(27, 14, 1));
    assert_eq!(frame.events_containing("TokenRejected"), 1);
    assert_eq!(frame.screens().len(), 2);

    frame.press(at(27, 14, 2), Press::Short);
    frame.run_until(at(27, 14, 6));
    assert_eq!(frame.events_containing("TokenRejected"), 2);
    assert!(frame.controller.is_paired());
    assert_eq!(frame.screens().len(), 2);

    museum.state().codes.claim_after_polls = 1000;
    frame.run_until(at(27, 14, 8));
    assert!(!frame.controller.is_paired());
    let drawn = &frame.device().drawn;
    assert_eq!(drawn[2], (at(27, 14, 7), status(Status::Unpaired)));
    assert_eq!(drawn[3], (at(27, 14, 7) + 30, pairing("CODE02")));
    assert_eq!(frame.events_containing("Unpaired(Revoked)"), 1);
}

#[test]
fn a_valid_token_between_strikes_starts_the_count_again() {
    let museum = album(4);
    let mut frame = Harness::paired(&museum);
    museum.state().revoked = true;
    frame.run_until(at(27, 14, 1));
    museum.state().revoked = false;
    frame.run_until(at(27, 14, 6));
    assert_eq!(frame.photos().last().unwrap().0, at(27, 14, 5));

    museum.state().revoked = true;
    museum.state().codes.claim_after_polls = 1000;
    frame.run_until(at(28, 2, 1));
    assert!(frame.controller.is_paired());
    frame.run_until(at(28, 2, 6));
    assert!(!frame.controller.is_paired());
    assert_eq!(frame.events_containing("Unpaired(Revoked)"), 1);
}

#[test]
fn transient_failures_keep_the_photo_and_retry_with_backoff() {
    let museum = album(4);
    let mut frame = Harness::paired(&museum);
    museum.state().unreachable = true;
    frame.run_until(at(27, 14, 30));
    assert_eq!(frame.screens().len(), 2);
    assert_eq!(frame.events_containing("SyncFailed"), 5);

    museum.state().unreachable = false;
    frame.run_until(at(27, 14, 50));
    let photos = frame.photos();
    assert_eq!(photos.len(), 2);
    assert_eq!(photos[1].0, at(27, 14, 48));
    assert_eq!(frame.screens().len(), 3);
}

#[test]
fn ente_is_unreachable_only_after_repeated_failures_without_a_photo() {
    let museum = album(2);
    museum.state().unreachable = true;
    let mut frame = Harness::boot(&museum, Device::at(at(27, 10, 0)));
    frame.run_until(at(27, 10, 1));
    assert!(frame.screens().is_empty());
    frame.run_until(at(27, 10, 5));
    assert_eq!(
        frame.device().drawn,
        [(at(27, 10, 2), status(Status::Unreachable))]
    );

    museum.state().unreachable = false;
    frame.run_until(at(27, 10, 6));
    let screens = frame.screens();
    assert_eq!(screens[1], pairing("CODE01"));
    assert!(matches!(screens[2], Screen::Photo { .. }));
}

#[test]
fn a_failing_first_sync_after_pairing_eventually_says_ente_is_unreachable() {
    let museum = album(2);
    museum.state().failing_status = Some(503);
    let mut frame = Harness::boot(&museum, Device::at(at(27, 10, 0)));
    frame.run_until(at(27, 10, 3));
    assert_eq!(frame.screens(), [pairing("CODE01")]);
    frame.run_until(at(27, 10, 4));
    assert_eq!(
        frame.screens(),
        [pairing("CODE01"), status(Status::Unreachable)]
    );
    museum.state().failing_status = None;
    frame.run_until(at(27, 10, 9));
    assert!(matches!(frame.screens()[2], Screen::Photo { .. }));
}

#[test]
fn wifi_trouble_names_the_network_but_never_replaces_a_photo() {
    let museum = album(3);
    let mut device = Device::at(at(27, 10, 0));
    device.wifi_down = true;
    let mut frame = Harness::boot(&museum, device);
    frame.run_until(at(27, 10, 10));
    let wifi = status(Status::WifiDown {
        network: NETWORK.to_owned(),
    });
    assert_eq!(frame.screens(), std::slice::from_ref(&wifi));
    assert_eq!(museum.state().requests.len(), 0);

    frame.device_mut().wifi_down = false;
    frame.run_until(at(27, 10, 11));
    assert_eq!(frame.screens()[1], pairing("CODE01"));
    assert!(matches!(frame.screens()[2], Screen::Photo { .. }));

    frame.device_mut().wifi_down = true;
    frame.run_until(at(27, 15, 0));
    assert_eq!(frame.screens().len(), 3);
    assert!(frame.events_containing("NetworkFailed") >= 4);
    frame.device_mut().wifi_down = false;
    frame.run_until(at(27, 15, 30));
    assert_eq!(frame.photos().len(), 2);
}

#[test]
fn an_album_without_photos_says_so_once() {
    let museum = Museum::new("Office");
    museum.add_video(1);
    museum.add_video(2);
    let mut frame = Harness::paired(&museum);
    let empty = status(Status::EmptyAlbum {
        album: Some("Office".to_owned()),
    });
    assert_eq!(frame.screens(), [pairing("CODE01"), empty]);
    frame.run_until(at(27, 20, 30));
    assert_eq!(frame.screens().len(), 2);
    assert_eq!(frame.events_containing("Album { name"), 1);

    museum.add_photo(3);
    frame.run_until(at(28, 2, 1));
    assert_eq!(frame.photos(), [(at(28, 2, 0), 3)]);
}

#[test]
fn an_empty_album_replaces_a_removed_photo() {
    let museum = album(1);
    let mut frame = Harness::paired(&museum);
    museum.delete(1);
    frame.run_until(at(27, 14, 1));
    assert_eq!(
        frame.screens().last().unwrap(),
        &status(Status::EmptyAlbum {
            album: Some("Office".to_owned())
        })
    );
}

#[test]
fn originals_fall_back_to_thumbnails() {
    let museum = Museum::new("Office");
    let thumbnail = jpeg(48, 64, 1);
    let original = jpeg(96, 128, 1);
    for (id, original) in [(1, &b"not a jpeg"[..]), (2, &original[..])] {
        museum.add(&Upload {
            id,
            file_type: 0,
            title: "IMG_0001.JPG",
            dimensions: Some((3024, 4032)),
            thumbnail: &thumbnail,
            original,
        });
    }
    let mut frame = Harness::boot_with(
        &museum,
        Device::at(at(27, 10, 0)),
        Panel::Spectra6In7_3.profile(),
    );
    frame.press(at(27, 10, 30), Press::Short);
    frame.run_until(at(27, 10, 31));
    assert_eq!(frame.photos().len(), 2);
    assert_eq!(frame.events_containing("OriginalFailed { id: 1"), 1);
    assert_eq!(
        frame.events_containing("PhotoShown { id: 1, source: Thumbnail, width: 48, height: 64"),
        1
    );
    assert_eq!(
        frame.events_containing("PhotoShown { id: 2, source: Original, width: 96, height: 128"),
        1
    );
}

#[test]
fn a_reboot_keeps_the_photo_the_cursor_and_the_cycle() {
    let museum = album(5);
    let mut frame = Harness::paired(&museum);
    frame.run_until(at(27, 14, 1));
    let before: Vec<i64> = frame.photos().iter().map(|&(_, id)| id).collect();
    let requests = museum.state().requests.len();

    let mut frame = frame.reboot(&museum, at(27, 15, 0));
    frame.run_until(at(28, 1, 59));
    assert!(frame.screens().is_empty());
    assert_eq!(frame.events_containing("PhotoKept"), 1);
    assert_eq!(museum.state().requests.len(), requests);

    frame.run_until(at(28, 2, 1));
    assert_eq!(frame.photos().len(), 1);
    assert_eq!(museum.diff_requests().last(), Some(&50));

    let mut ids = before;
    ids.extend(frame.photos().iter().map(|&(_, id)| id));
    let mut frame = frame.reboot(&museum, at(28, 15, 0));
    frame.run_until(at(29, 2, 1));
    ids.extend(frame.photos().iter().map(|&(_, id)| id));
    assert_eq!(frame.photos()[0].0, at(28, 15, 0));
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4, 5]);
    assert!(!museum.diff_requests()[3..].contains(&0));
}

#[test]
fn a_reboot_keeps_the_photo_once_the_clock_is_set() {
    let museum = album(5);
    let mut frame = Harness::paired(&museum);
    frame.run_until(at(27, 14, 1));
    let mut device = Device::at(at(27, 15, 0));
    device.store = frame.device().store.clone();
    device.clock_unset = true;
    let mut frame = Harness::boot(&museum, device);
    frame.run_until(at(27, 15, 1));
    assert!(frame.screens().is_empty(), "{:?}", frame.screens());
    assert_eq!(frame.events_containing("PhotoKept"), 1);
}

#[test]
fn corrupted_progress_falls_back_to_a_fresh_sync() {
    let museum = album(3);
    let mut frame = Harness::paired(&museum);
    frame
        .device_mut()
        .store
        .insert(PROGRESS_KEY.to_owned(), b"{\"version\":1,\"libr".to_vec());
    let mut frame = frame.reboot(&museum, at(27, 11, 0));
    frame.run_until(at(27, 11, 1));
    assert_eq!(frame.events_containing("ProgressUnreadable"), 1);
    assert_eq!(museum.diff_requests(), [0, 20, 0, 20]);
    assert_eq!(frame.photos().len(), 1);
    assert_eq!(frame.controller.library().len(), 3);

    frame
        .device_mut()
        .store
        .insert(PAIRING_KEY.to_owned(), b"not json".to_vec());
    let mut frame = frame.reboot(&museum, at(27, 11, 30));
    frame.run_until(at(27, 11, 31));
    assert_eq!(frame.events_containing("PairingUnreadable"), 1);
    assert_eq!(frame.screens()[0], pairing("CODE02"));
}

#[test]
fn a_partly_read_diff_page_changes_nothing() {
    for broken in [false, true] {
        let museum = album(2);
        let mut frame = Harness::paired(&museum);
        let saved = frame.device().store[PROGRESS_KEY].clone();
        museum.add_photo(3);
        museum.add_photo(4);
        {
            let mut state = museum.state();
            state.truncate_diff = !broken;
            state.break_diff = broken;
        }
        frame.run_until(at(27, 14, 0) + 30);
        assert_eq!(frame.events_containing("SyncFailed"), 1);
        assert_eq!(frame.controller.library().len(), 2);
        assert_eq!(frame.controller.library().cursor(), 20);
        assert_eq!(frame.device().store[PROGRESS_KEY], saved);

        {
            let mut state = museum.state();
            state.truncate_diff = false;
            state.break_diff = false;
        }
        frame.run_until(at(27, 14, 2));
        assert_eq!(frame.controller.library().len(), 4);
        assert_eq!(frame.controller.library().cursor(), 40);
    }
}
