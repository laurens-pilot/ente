mod link;
pub mod models;

use std::ops::Range;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use esp_idf_svc::hal::gpio::{Input, Output, PinDriver};
use log::info;

pub use link::Link;

const POWER_OFF: u8 = 0x02;
const POWER_ON: u8 = 0x04;
const DEEP_SLEEP: u8 = 0x07;
const DATA_START_TRANSMISSION: u8 = 0x10;
const DISPLAY_REFRESH: u8 = 0x12;

const POWER_OFF_ARGUMENT: u8 = 0x00;
const DEEP_SLEEP_CHECK_CODE: u8 = 0xA5;

const SUPPLY_SETTLE: Duration = Duration::from_millis(100);
const RESET_PULSE: Duration = Duration::from_millis(20);
const RESET_SETTLE: Duration = Duration::from_millis(50);
const RESET_TIMEOUT: Duration = Duration::from_secs(2);
const POWER_TIMEOUT: Duration = Duration::from_secs(10);
const BUSY_POLL: Duration = Duration::from_millis(10);
const DEEP_SLEEP_SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Color {
    Black = 0x0,
    White = 0x1,
    Yellow = 0x2,
    Red = 0x3,
    Blue = 0x5,
    Green = 0x6,
}

impl Color {
    pub const ALL: [Self; 6] = [
        Self::Black,
        Self::White,
        Self::Yellow,
        Self::Red,
        Self::Blue,
        Self::Green,
    ];

    pub const fn code(self) -> u8 {
        self as u8
    }
}

pub struct Step {
    pub primary_only: bool,
    pub command: u8,
    pub data: &'static [u8],
}

pub struct Model {
    pub name: &'static str,
    pub width: usize,
    pub height: usize,
    pub controllers: usize,
    pub init: &'static [Step],
    pub refresh_argument: u8,
    pub refresh_timeout: Duration,
}

impl Model {
    pub const fn frame_len(&self) -> usize {
        self.width * self.height / 2
    }

    fn controller_columns(&self, controller: usize) -> Range<usize> {
        let width = self.width / self.controllers;
        controller * width..(controller + 1) * width
    }
}

pub struct Lines {
    pub power: PinDriver<'static, Output>,
    pub reset: PinDriver<'static, Output>,
    pub busy: PinDriver<'static, Input>,
}

pub struct Panel {
    model: &'static Model,
    link: Link,
    lines: Lines,
    chip_selects: Vec<PinDriver<'static, Output>>,
}

impl Panel {
    pub fn new(
        model: &'static Model,
        link: Link,
        lines: Lines,
        chip_selects: Vec<PinDriver<'static, Output>>,
    ) -> Result<Self> {
        ensure!(
            chip_selects.len() == model.controllers,
            "{} needs {} chip selects, got {}",
            model.name,
            model.controllers,
            chip_selects.len()
        );
        let mut panel = Self {
            model,
            link,
            lines,
            chip_selects,
        };
        panel.ground_lines()?;
        Ok(panel)
    }

    pub fn name(&self) -> &'static str {
        self.model.name
    }

    pub fn width(&self) -> usize {
        self.model.width
    }

    pub fn height(&self) -> usize {
        self.model.height
    }

    pub fn frame_len(&self) -> usize {
        self.model.frame_len()
    }

    pub fn show(&mut self, frame: &[u8]) -> Result<()> {
        ensure!(
            frame.len() == self.frame_len(),
            "frame has {} bytes, {} needs {}",
            frame.len(),
            self.model.name,
            self.frame_len()
        );
        let started = Instant::now();
        let drawn = self.draw(frame);
        let shut_down = self.shut_down();
        info!(
            "{} show finished in {} ms",
            self.model.name,
            started.elapsed().as_millis()
        );
        drawn.and(shut_down)
    }

    fn draw(&mut self, frame: &[u8]) -> Result<()> {
        self.power_up()?;
        for step in self.model.init {
            let controllers = if step.primary_only {
                0..1
            } else {
                self.every_controller()
            };
            self.send(controllers, step.command, step.data)?;
        }
        self.wait_until_idle("init", POWER_TIMEOUT)?;
        for controller in 0..self.chip_selects.len() {
            self.upload(controller, frame)?;
        }
        self.send(self.every_controller(), POWER_ON, &[])?;
        self.wait_until_idle("power on", POWER_TIMEOUT)?;
        self.send(
            self.every_controller(),
            DISPLAY_REFRESH,
            &[self.model.refresh_argument],
        )?;
        self.wait_until_idle("refresh", self.model.refresh_timeout)
    }

    fn shut_down(&mut self) -> Result<()> {
        let powered_off = self
            .send(self.every_controller(), POWER_OFF, &[POWER_OFF_ARGUMENT])
            .and_then(|()| self.wait_until_idle("power off", POWER_TIMEOUT));
        let asleep = self.send(
            self.every_controller(),
            DEEP_SLEEP,
            &[DEEP_SLEEP_CHECK_CODE],
        );
        thread::sleep(DEEP_SLEEP_SETTLE);
        let released = self.release();
        powered_off.and(asleep).and(released)
    }

    fn power_up(&mut self) -> Result<()> {
        self.lines.power.set_high()?;
        thread::sleep(SUPPLY_SETTLE);
        self.deselect_all()?;
        self.lines.reset.set_low()?;
        thread::sleep(RESET_PULSE);
        self.lines.reset.set_high()?;
        thread::sleep(RESET_SETTLE);
        self.wait_until_idle("reset", RESET_TIMEOUT)
    }

    fn release(&mut self) -> Result<()> {
        self.deselect_all()?;
        self.link.idle_low()?;
        self.ground_lines()
    }

    fn ground_lines(&mut self) -> Result<()> {
        for chip_select in &mut self.chip_selects {
            chip_select.set_low()?;
        }
        self.lines.reset.set_low()?;
        self.lines.power.set_low()?;
        Ok(())
    }

    fn upload(&mut self, controller: usize, frame: &[u8]) -> Result<()> {
        let stride = self.model.width / 2;
        let columns = self.model.controller_columns(controller);
        let bytes = columns.start / 2..columns.end / 2;
        self.select(controller..controller + 1)?;
        let rows = frame.chunks_exact(stride).map(|row| &row[bytes.clone()]);
        let sent = self
            .link
            .command(DATA_START_TRANSMISSION)
            .and_then(|()| self.link.data(rows));
        let deselected = self.deselect_all();
        sent.and(deselected)
    }

    fn every_controller(&self) -> Range<usize> {
        0..self.chip_selects.len()
    }

    fn send(&mut self, controllers: Range<usize>, command: u8, data: &[u8]) -> Result<()> {
        self.select(controllers)?;
        let sent = self
            .link
            .command(command)
            .and_then(|()| self.link.data([data]));
        let deselected = self.deselect_all();
        sent.and(deselected)
    }

    fn select(&mut self, controllers: Range<usize>) -> Result<()> {
        for chip_select in &mut self.chip_selects[controllers] {
            chip_select.set_low()?;
        }
        Ok(())
    }

    fn deselect_all(&mut self) -> Result<()> {
        for chip_select in &mut self.chip_selects {
            chip_select.set_high()?;
        }
        Ok(())
    }

    fn wait_until_idle(&self, phase: &str, timeout: Duration) -> Result<()> {
        let started = Instant::now();
        while self.lines.busy.is_low() {
            if started.elapsed() > timeout {
                bail!(
                    "{} stayed busy for {} ms during {phase}",
                    self.model.name,
                    timeout.as_millis()
                );
            }
            thread::sleep(BUSY_POLL);
        }
        info!(
            "{} {phase} took {} ms",
            self.model.name,
            started.elapsed().as_millis()
        );
        Ok(())
    }
}
