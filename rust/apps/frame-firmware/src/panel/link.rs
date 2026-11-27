use anyhow::Result;
use esp_idf_svc::hal::gpio::{Output, PinDriver};
use esp_idf_svc::hal::spi::{SpiBusDriver, SpiDriver};

pub const CHUNK_BYTES: usize = 4000;

pub struct Link {
    bus: SpiBusDriver<'static, SpiDriver<'static>>,
    data_command: PinDriver<'static, Output>,
    staging: Vec<u8>,
}

impl Link {
    pub fn new(
        bus: SpiBusDriver<'static, SpiDriver<'static>>,
        data_command: PinDriver<'static, Output>,
    ) -> Self {
        Self {
            bus,
            data_command,
            staging: Vec::with_capacity(CHUNK_BYTES),
        }
    }

    pub fn command(&mut self, command: u8) -> Result<()> {
        self.data_command.set_low()?;
        self.bus.write(&[command])?;
        self.data_command.set_high()?;
        Ok(())
    }

    pub fn data<'a>(&mut self, pieces: impl IntoIterator<Item = &'a [u8]>) -> Result<()> {
        self.staging.clear();
        for piece in pieces {
            for part in piece.chunks(CHUNK_BYTES) {
                if self.staging.len() + part.len() > CHUNK_BYTES {
                    self.flush()?;
                }
                self.staging.extend_from_slice(part);
            }
        }
        self.flush()
    }

    pub fn idle_low(&mut self) -> Result<()> {
        self.bus.write(&[0])?;
        self.data_command.set_low()?;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if !self.staging.is_empty() {
            self.bus.write(&self.staging)?;
            self.staging.clear();
        }
        Ok(())
    }
}
