use anyhow::Result;
use esp_idf_svc::hal::gpio::{AnyIOPin, Input, InputPin, Output, OutputPin, PinDriver, Pins, Pull};
use esp_idf_svc::hal::spi::config::{Config, DriverConfig, MODE_0};
use esp_idf_svc::hal::spi::{Dma, SPI2, SpiBusDriver, SpiDriver};
use esp_idf_svc::hal::units::MegaHertz;

use crate::panel::{Lines, Link, Panel, models};

#[cfg(all(feature = "ee02", feature = "ee04-7in3"))]
compile_error!("Enable exactly one board feature: ee02 or ee04-7in3");

#[cfg(not(any(feature = "ee02", feature = "ee04-7in3")))]
compile_error!("Enable a board feature: ee02 or ee04-7in3");

#[cfg(feature = "ee02")]
pub const FRAME_PANEL: ente_frame::Panel = ente_frame::Panel::Spectra6In13_3;

#[cfg(feature = "ee04-7in3")]
pub const FRAME_PANEL: ente_frame::Panel = ente_frame::Panel::Spectra6In7_3;

const SPI_CLOCK: MegaHertz = MegaHertz(10);
const SPI_MAX_TRANSFER_BYTES: usize = 4096;

pub struct Board {
    pub name: &'static str,
    pub panel: Panel,
    buttons: [PinDriver<'static, Input>; 3],
}

impl Board {
    pub fn new(pins: Pins, spi: SPI2<'static>) -> Result<Self> {
        let lines = Lines {
            power: low_output(pins.gpio43)?,
            reset: low_output(pins.gpio38)?,
            busy: PinDriver::input(pins.gpio4, Pull::Floating)?,
        };
        #[cfg(feature = "ee02")]
        let (name, model, chip_selects) = (
            "XIAO ePaper EE02",
            &models::SPECTRA6_13IN3,
            vec![low_output(pins.gpio44)?, low_output(pins.gpio41)?],
        );
        #[cfg(feature = "ee04-7in3")]
        let (name, model, chip_selects) = (
            "XIAO ePaper EE04",
            &models::SPECTRA6_7IN3,
            vec![low_output(pins.gpio44)?],
        );
        let link = link(spi, pins.gpio7, pins.gpio9, pins.gpio10)?;
        Ok(Self {
            name,
            panel: Panel::new(model, link, lines, chip_selects)?,
            buttons: buttons(pins.gpio2, pins.gpio3, pins.gpio5)?,
        })
    }

    pub fn any_button_pressed(&self) -> bool {
        self.buttons.iter().any(PinDriver::is_low)
    }
}

fn low_output(pin: impl OutputPin + 'static) -> Result<PinDriver<'static, Output>> {
    let mut driver = PinDriver::output(pin)?;
    driver.set_low()?;
    Ok(driver)
}

fn buttons(
    first: impl InputPin + 'static,
    second: impl InputPin + 'static,
    third: impl InputPin + 'static,
) -> Result<[PinDriver<'static, Input>; 3]> {
    Ok([
        PinDriver::input(first, Pull::Floating)?,
        PinDriver::input(second, Pull::Floating)?,
        PinDriver::input(third, Pull::Floating)?,
    ])
}

fn link(
    spi: SPI2<'static>,
    clock: impl OutputPin + 'static,
    data_out: impl OutputPin + 'static,
    data_command: impl OutputPin + 'static,
) -> Result<Link> {
    let driver = SpiDriver::new(
        spi,
        clock,
        data_out,
        None::<AnyIOPin<'static>>,
        &DriverConfig::new().dma(Dma::Auto(SPI_MAX_TRANSFER_BYTES)),
    )?;
    let bus = SpiBusDriver::new(
        driver,
        &Config::new().baudrate(SPI_CLOCK.into()).data_mode(MODE_0),
    )?;
    Ok(Link::new(bus, low_output(data_command)?))
}
