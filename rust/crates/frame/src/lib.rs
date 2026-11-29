mod client;
mod color;
pub mod controller;
mod error;
pub mod image;
mod library;
mod pairing;
pub mod panel;
mod picker;
pub mod record;
mod remote;
mod schedule;
mod screen;
mod secret;
pub mod swatch;
pub mod transport;

pub use client::{Client, DEFAULT_ENDPOINT, Shown, Source, SyncSummary};
pub use controller::{Controller, Press, Screen, Settings, Wake};
pub use ente_cast::ReceiverCredentials;
pub use error::{Error, Result};
pub use library::{Counts, Kind, Library, MAX_ORIGINAL_BYTES, Original, Photo};
pub use pairing::{PAIRING_CODE_LIFETIME_SECONDS, Pairing, PairingStatus};
pub use panel::{Orientation, Panel, PanelProfile, Rotation};
pub use picker::Picker;
pub use schedule::{
    DAILY_SLOT_MINUTES, IST_UTC_OFFSET_MINUTES, LocalTime, SLOT_SPREAD_MINUTES, slot_delay_minutes,
};
pub use screen::{Status, pairing_screen, status_screen};
