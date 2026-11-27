use std::time::Instant;

use anyhow::{Context, Result, bail};
use ente_frame::controller::{PAIRING_KEY, PROGRESS_KEY, PlatformError};
use ente_frame::record::{Flash, Records};
use esp_idf_svc::nvs::{EspDefaultNvs, EspDefaultNvsPartition};
use esp_idf_svc::partition::EspPartition;
use log::{info, warn};

const NAMESPACE: &str = "frame";
const PAIRING_MAX_BYTES: usize = 1024;
const CACHE_PARTITION: &str = "cache";
const FLASH_CHUNK_BYTES: usize = 4096;

pub struct Store {
    nvs: EspDefaultNvs,
    progress: Option<Records<Cache>>,
}

impl Store {
    pub fn open(partition: EspDefaultNvsPartition) -> Result<Self> {
        let progress = match Cache::open() {
            Ok(cache) => {
                let records = Records::new(cache);
                info!(
                    "Progress is kept in the {CACHE_PARTITION} partition, up to {} KiB per record",
                    records.max_payload() / 1024
                );
                Some(records)
            }
            Err(failure) => {
                warn!("Progress will not survive a restart: {failure:#}");
                None
            }
        };
        Ok(Self {
            nvs: EspDefaultNvs::new(partition, NAMESPACE, true)?,
            progress,
        })
    }

    pub fn load(&mut self, key: &str) -> Result<Option<Vec<u8>>> {
        match key {
            PAIRING_KEY => {
                let mut buffer = vec![0; PAIRING_MAX_BYTES];
                Ok(self.nvs.get_blob(key, &mut buffer)?.map(<[u8]>::to_vec))
            }
            PROGRESS_KEY => {
                let started = Instant::now();
                let loaded = self.records()?.load()?;
                info!(
                    "Read {} B of progress in {} ms",
                    loaded.as_ref().map_or(0, Vec::len),
                    started.elapsed().as_millis()
                );
                Ok(loaded)
            }
            _ => bail!("unknown key {key}"),
        }
    }

    pub fn save(&mut self, key: &str, value: &[u8]) -> Result<()> {
        match key {
            PAIRING_KEY => self.nvs.set_blob(key, value)?,
            PROGRESS_KEY => {
                let started = Instant::now();
                self.records()?.save(value)?;
                info!(
                    "Wrote {} B of progress in {} ms",
                    value.len(),
                    started.elapsed().as_millis()
                );
            }
            _ => bail!("unknown key {key}"),
        }
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> Result<()> {
        match key {
            PAIRING_KEY => {
                self.nvs.remove(key)?;
            }
            PROGRESS_KEY => self.records()?.clear()?,
            _ => bail!("unknown key {key}"),
        }
        Ok(())
    }

    fn records(&mut self) -> Result<&mut Records<Cache>> {
        self.progress
            .as_mut()
            .with_context(|| format!("the {CACHE_PARTITION} partition is unavailable"))
    }
}

struct Cache(EspPartition);

impl Cache {
    #[expect(
        unsafe_code,
        reason = "The cache partition is opened once, so no other handle aliases it"
    )]
    fn open() -> Result<Self> {
        let partition = unsafe { EspPartition::new(CACHE_PARTITION) }?
            .with_context(|| format!("there is no {CACHE_PARTITION} partition"))?;
        if partition.readonly() {
            bail!("the {CACHE_PARTITION} partition is read-only");
        }
        Ok(Self(partition))
    }
}

impl Flash for Cache {
    fn capacity(&self) -> usize {
        self.0.size()
    }

    fn read(&mut self, offset: usize, buffer: &mut [u8]) -> Result<(), PlatformError> {
        for (index, chunk) in buffer.chunks_mut(FLASH_CHUNK_BYTES).enumerate() {
            self.0
                .read(offset + index * FLASH_CHUNK_BYTES, chunk)
                .map_err(PlatformError::new)?;
        }
        Ok(())
    }

    fn erase(&mut self, offset: usize, length: usize) -> Result<(), PlatformError> {
        self.0.erase(offset, length).map_err(PlatformError::new)
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), PlatformError> {
        for (index, chunk) in data.chunks(FLASH_CHUNK_BYTES).enumerate() {
            self.0
                .write(offset + index * FLASH_CHUNK_BYTES, chunk)
                .map_err(PlatformError::new)?;
        }
        Ok(())
    }
}
