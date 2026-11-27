use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::http::Method;
use esp_idf_svc::http::client::{Configuration as HttpConfiguration, EspHttpConnection};
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sntp::{EspSntp, SyncStatus};
use esp_idf_svc::sys::esp_crt_bundle_attach;
use esp_idf_svc::wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi};
use log::{info, warn};

const CONNECT_RETRY_DELAY: Duration = Duration::from_secs(5);
const SNTP_TIMEOUT: Duration = Duration::from_secs(30);
const SNTP_POLL: Duration = Duration::from_millis(250);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const RESPONSE_PREVIEW_BYTES: usize = 512;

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

pub fn connect(
    modem: Modem<'static>,
    event_loop: EspSystemEventLoop,
    nvs: EspDefaultNvsPartition,
    credentials: &WifiCredentials,
) -> Result<BlockingWifi<EspWifi<'static>>> {
    let mut wifi = BlockingWifi::wrap(
        EspWifi::new(modem, event_loop.clone(), Some(nvs))?,
        event_loop,
    )?;
    wifi.set_configuration(&Configuration::Client(ClientConfiguration {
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
    wifi.start()?;
    info!("Wi-Fi connecting to {}", credentials.ssid);
    join(&mut wifi)?;
    wifi.wait_netif_up()?;
    let address = wifi.wifi().sta_netif().get_ip_info()?.ip;
    info!("Wi-Fi connected to {} as {address}", credentials.ssid);
    Ok(wifi)
}

pub fn reconnect(wifi: &mut BlockingWifi<EspWifi<'static>>) -> Result<()> {
    if wifi.is_connected()? {
        return Ok(());
    }
    warn!("Wi-Fi dropped; reconnecting");
    join(wifi)?;
    wifi.wait_netif_up()?;
    Ok(())
}

fn join(wifi: &mut BlockingWifi<EspWifi<'static>>) -> Result<()> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match wifi.connect() {
            Ok(()) => return Ok(()),
            Err(error) => {
                warn!("Wi-Fi connect attempt {attempt} failed: {error}");
                thread::sleep(CONNECT_RETRY_DELAY);
            }
        }
    }
}

pub fn sync_time() -> Result<EspSntp<'static>> {
    let sntp = EspSntp::new_default()?;
    let started = Instant::now();
    while sntp.get_sync_status() != SyncStatus::Completed {
        if started.elapsed() > SNTP_TIMEOUT {
            bail!("SNTP did not sync within {} s", SNTP_TIMEOUT.as_secs());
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

pub fn get(url: &str) -> Result<(u16, String)> {
    let mut connection = EspHttpConnection::new(&HttpConfiguration {
        crt_bundle_attach: Some(esp_crt_bundle_attach),
        timeout: Some(HTTP_TIMEOUT),
        ..Default::default()
    })?;
    connection.initiate_request(Method::Get, url, &[])?;
    connection.initiate_response()?;
    let status = connection.status();
    let mut body = vec![0; RESPONSE_PREVIEW_BYTES];
    let mut filled = 0;
    while filled < body.len() {
        let read = connection.read(&mut body[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    body.truncate(filled);
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}
