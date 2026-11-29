mod app;
#[cfg(feature = "bench")]
mod bench;
mod board;
mod memory;
mod network;
mod panel;
mod pattern;
mod store;
mod transport;

use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use ente_frame::{Client, Controller, DEFAULT_ENDPOINT, Rotation, Settings, slot_delay_minutes};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use log::{error, info, warn};

use app::Hardware;
use board::Board;
use memory::Memory;
use network::{Wifi, WifiCredentials};
use store::Store;
use transport::EspTransport;

const IDLE: Duration = Duration::from_secs(3600);

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let mut board = Board::new(peripherals.pins, peripherals.spi2)?;
    let rotation: Rotation = option_env!("FRAME_ROTATION").unwrap_or("0").parse()?;
    let profile = board::FRAME_PANEL.profile().rotated(rotation);
    ensure!(
        profile.frame_bytes() == board.panel.frame_len(),
        "the {} profile does not match the panel driver",
        board::FRAME_PANEL.id()
    );
    info!(
        "{} with {} panel, {}x{} canvas ({rotation:?}); {}",
        board.name,
        board.panel.name(),
        profile.width,
        profile.height,
        Memory::now()
    );

    let test_pattern = board.any_button_pressed();
    if test_pattern {
        info!("Button held at boot: showing the test pattern");
        show_test_pattern(&mut board);
    }

    #[cfg(feature = "bench")]
    bench::run(&mut board, &profile);

    let Some(credentials) = WifiCredentials::from_build() else {
        warn!("No Wi-Fi configured; set FRAME_WIFI_SSID and FRAME_WIFI_PASSWORD at build time");
        loop {
            thread::sleep(IDLE);
        }
    };
    let event_loop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?;
    let wifi = Wifi::start(peripherals.modem, event_loop, nvs.clone(), &credentials)?;
    let store = Store::open(nvs)?;

    let originals = option_env!("FRAME_ORIGINALS") == Some("1");
    info!(
        "Original JPEGs are {}",
        if originals { "enabled" } else { "disabled" }
    );
    let slot_delay_minutes = slot_delay_minutes(&wifi.mac()?);
    info!("Photos change at 02:{slot_delay_minutes:02} and 14:{slot_delay_minutes:02}");
    let settings = Settings {
        profile,
        originals,
        seed: random_seed(),
        slot_delay_minutes,
    };
    let client = Client::new(EspTransport::new(DEFAULT_ENDPOINT), DEFAULT_ENDPOINT);
    let mut controller = Controller::new(client, Hardware::new(board, wifi, store), settings);
    if test_pattern || cfg!(feature = "bench") {
        controller.forget_screen();
    }
    controller.run()
}

fn show_test_pattern(board: &mut Board) {
    let started = Instant::now();
    let frame = pattern::test_pattern(board.panel.width(), board.panel.height());
    info!(
        "Test pattern of {} bytes built in {} ms",
        frame.len(),
        started.elapsed().as_millis()
    );
    if let Err(failure) = board.panel.show(&frame) {
        error!("Test pattern failed: {failure:#}");
    }
}

fn random_seed() -> u64 {
    let bytes: [u8; 8] = ente_core::crypto::random_bytes(8)
        .try_into()
        .unwrap_or_default();
    u64::from_le_bytes(bytes)
}
