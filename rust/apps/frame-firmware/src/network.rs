use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sntp::{EspSntp, SyncStatus};
use esp_idf_svc::wifi::{
    AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi, PowerSaveMode,
};
use log::{info, warn};

const JOIN_ATTEMPTS: u32 = 3;
const JOIN_RETRY_DELAY: Duration = Duration::from_secs(5);
const SNTP_TIMEOUT: Duration = Duration::from_secs(30);
const SNTP_POLL: Duration = Duration::from_millis(250);

pub struct WifiCredentials {
    ssid: &'static str,
    password: &'static str,
}

impl WifiCredentials {
    pub fn from_build() -> Option<Self> {
        let ssid = option_env!("FRAME_WIFI_SSID").filter(|ssid| !ssid.is_empty())?;
        Some(Self {
            ssid,
            password: option_env!("FRAME_WIFI_PASSWORD").unwrap_or_default(),
        })
    }
}

pub struct Wifi {
    driver: BlockingWifi<EspWifi<'static>>,
    ssid: &'static str,
    sntp: Option<EspSntp<'static>>,
}

impl Wifi {
    pub fn start(
        modem: Modem<'static>,
        event_loop: EspSystemEventLoop,
        nvs: EspDefaultNvsPartition,
        credentials: &WifiCredentials,
    ) -> Result<Self> {
        let mut driver = BlockingWifi::wrap(
            EspWifi::new(modem, event_loop.clone(), Some(nvs))?,
            event_loop,
        )?;
        driver.set_configuration(&Configuration::Client(ClientConfiguration {
            ssid: credentials
                .ssid
                .try_into()
                .map_err(|_| anyhow!("Wi-Fi SSID is longer than 32 bytes"))?,
            password: credentials
                .password
                .try_into()
                .map_err(|_| anyhow!("Wi-Fi password is longer than 64 bytes"))?,
            auth_method: if credentials.password.is_empty() {
                AuthMethod::None
            } else {
                AuthMethod::WPA2Personal
            },
            ..Default::default()
        }))?;
        driver.start()?;
        driver.wifi_mut().set_power_save(PowerSaveMode::None)?;
        Ok(Self {
            driver,
            ssid: credentials.ssid,
            sntp: None,
        })
    }

    pub fn ssid(&self) -> &str {
        self.ssid
    }

    pub fn mac(&self) -> Result<[u8; 6]> {
        Ok(self.driver.wifi().sta_netif().get_mac()?)
    }

    pub fn connect(&mut self) -> Result<()> {
        if !self.driver.is_connected()? {
            info!("Wi-Fi connecting to {}", self.ssid);
            self.join()?;
            self.driver.wait_netif_up()?;
            let address = self.driver.wifi().sta_netif().get_ip_info()?.ip;
            info!("Wi-Fi connected to {} as {address}", self.ssid);
        }
        if self.sntp.is_none() {
            self.sntp = Some(start_sntp()?);
        }
        Ok(())
    }

    fn join(&mut self) -> Result<()> {
        for attempt in 1..=JOIN_ATTEMPTS {
            match self.driver.connect() {
                Ok(()) => return Ok(()),
                Err(failure) => {
                    warn!("Wi-Fi connect attempt {attempt} failed: {failure}");
                    if attempt < JOIN_ATTEMPTS {
                        thread::sleep(JOIN_RETRY_DELAY);
                    }
                }
            }
        }
        bail!(
            "could not join {} after {JOIN_ATTEMPTS} attempts",
            self.ssid
        )
    }
}

fn start_sntp() -> Result<EspSntp<'static>> {
    let sntp = EspSntp::new_default()?;
    let started = Instant::now();
    while sntp.get_sync_status() != SyncStatus::Completed {
        if started.elapsed() > SNTP_TIMEOUT {
            warn!(
                "SNTP did not sync within {} s; it keeps trying in the background",
                SNTP_TIMEOUT.as_secs()
            );
            return Ok(sntp);
        }
        thread::sleep(SNTP_POLL);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    info!(
        "SNTP synced in {} ms, Unix time {}",
        started.elapsed().as_millis(),
        now.as_secs()
    );
    Ok(sntp)
}
