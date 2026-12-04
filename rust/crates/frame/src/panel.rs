use std::str::FromStr;

use crate::color::{self, Lab, LinearRgb};

const NIBBLE: u8 = 0x0f;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Orientation {
    Portrait,
    Landscape,
    Square,
}

impl Orientation {
    pub fn of(width: u32, height: u32) -> Self {
        match width.cmp(&height) {
            std::cmp::Ordering::Less => Self::Portrait,
            std::cmp::Ordering::Greater => Self::Landscape,
            std::cmp::Ordering::Equal => Self::Square,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Ink {
    Black,
    White,
    Yellow,
    Red,
    Blue,
    Green,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteEntry {
    pub ink: Ink,
    pub code: u8,
    pub lab: Lab,
}

const fn entry(ink: Ink, code: u8, l: f32, a: f32, b: f32) -> PaletteEntry {
    PaletteEntry {
        ink,
        code,
        lab: Lab { l, a, b },
    }
}

const SPECTRA6_DATASHEET: [PaletteEntry; 6] = [
    entry(Ink::Black, 0x0, 12.0, 7.0, -11.0),
    entry(Ink::White, 0x1, 66.5, -4.0, 0.0),
    entry(Ink::Yellow, 0x2, 62.0, -11.0, 65.0),
    entry(Ink::Red, 0x3, 26.5, 41.0, 30.0),
    entry(Ink::Blue, 0x5, 34.0, 3.5, -37.0),
    entry(Ink::Green, 0x6, 35.0, -22.0, 15.0),
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Rotation {
    #[default]
    None,
    Clockwise,
    CounterClockwise,
}

impl Rotation {
    fn swaps_axes(self) -> bool {
        self != Self::None
    }
}

#[derive(Debug, thiserror::Error)]
#[error("unknown rotation {0}; use 0, 90 or 270")]
pub struct UnknownRotation(pub String);

impl FromStr for Rotation {
    type Err = UnknownRotation;

    fn from_str(degrees: &str) -> Result<Self, Self::Err> {
        match degrees {
            "0" => Ok(Self::None),
            "90" => Ok(Self::Clockwise),
            "270" => Ok(Self::CounterClockwise),
            _ => Err(UnknownRotation(degrees.to_owned())),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Panel {
    Spectra6In13_3,
    Spectra6In7_3,
}

impl Panel {
    pub const ALL: [Self; 2] = [Self::Spectra6In13_3, Self::Spectra6In7_3];

    pub fn id(self) -> &'static str {
        match self {
            Self::Spectra6In13_3 => "13in3",
            Self::Spectra6In7_3 => "7in3",
        }
    }

    pub fn profile(self) -> PanelProfile {
        let (width, height) = match self {
            Self::Spectra6In13_3 => (1200, 1600),
            Self::Spectra6In7_3 => (800, 480),
        };
        PanelProfile::new(width, height, SPECTRA6_DATASHEET.to_vec())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("unknown panel {0}")]
pub struct UnknownPanel(pub String);

impl FromStr for Panel {
    type Err = UnknownPanel;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|panel| panel.id() == id)
            .ok_or_else(|| UnknownPanel(id.to_owned()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelProfile {
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
    palette: Vec<PaletteEntry>,
    adapted: Vec<LinearRgb>,
}

impl PanelProfile {
    pub fn new(width: u32, height: u32, palette: Vec<PaletteEntry>) -> Self {
        let white = palette
            .iter()
            .find(|entry| entry.ink == Ink::White)
            .map_or(LinearRgb([1.0; 3]), |entry| {
                color::lab_to_linear_srgb(entry.lab)
            });
        let adapted = palette
            .iter()
            .map(|entry| color::lab_to_linear_srgb(entry.lab).adapted_to(white))
            .collect();
        Self {
            width,
            height,
            rotation: Rotation::None,
            palette,
            adapted,
        }
    }

    pub fn rotated(&self, rotation: Rotation) -> Self {
        let (width, height) = self.native_size();
        let (width, height) = if rotation.swaps_axes() {
            (height, width)
        } else {
            (width, height)
        };
        Self {
            width,
            height,
            rotation,
            ..self.clone()
        }
    }

    pub fn palette(&self) -> &[PaletteEntry] {
        &self.palette
    }

    pub fn orientation(&self) -> Orientation {
        Orientation::of(self.width, self.height)
    }

    pub fn frame_bytes(&self) -> usize {
        let (width, height) = self.native_size();
        row_bytes(width) * height as usize
    }

    pub fn preview_rgb(&self, code: u8) -> [u8; 3] {
        self.palette
            .iter()
            .zip(&self.adapted)
            .find(|(entry, _)| entry.code == code)
            .map_or([255, 0, 255], |(_, color)| color.to_srgb8())
    }

    fn native_size(&self) -> (u32, u32) {
        native_size(self.width, self.height, self.rotation)
    }

    pub(crate) fn adapted_palette(&self) -> &[LinearRgb] {
        &self.adapted
    }

    pub(crate) fn code(&self, index: usize) -> u8 {
        self.palette[index].code
    }

    pub(crate) fn ink_code(&self, ink: Ink) -> u8 {
        self.index_of(ink).map_or(0, |index| self.code(index))
    }

    pub(crate) fn index_of(&self, ink: Ink) -> Option<usize> {
        self.palette.iter().position(|entry| entry.ink == ink)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
    pub bytes: Vec<u8>,
}

impl Frame {
    pub fn new(profile: &PanelProfile, fill_code: u8) -> Self {
        let fill = fill_code & NIBBLE;
        Self {
            width: profile.width,
            height: profile.height,
            rotation: profile.rotation,
            bytes: vec![(fill << 4) | fill; profile.frame_bytes()],
        }
    }

    pub fn code(&self, x: u32, y: u32) -> u8 {
        let (index, shift) = self.position(x, y);
        (self.bytes[index] >> shift) & NIBBLE
    }

    pub fn set(&mut self, x: u32, y: u32, code: u8) {
        let (index, shift) = self.position(x, y);
        let byte = &mut self.bytes[index];
        *byte = (*byte & !(NIBBLE << shift)) | ((code & NIBBLE) << shift);
    }

    fn position(&self, x: u32, y: u32) -> (usize, u32) {
        let (x, y) = match self.rotation {
            Rotation::None => (x, y),
            Rotation::Clockwise => (self.height - 1 - y, x),
            Rotation::CounterClockwise => (y, self.width - 1 - x),
        };
        let row_bytes = row_bytes(native_size(self.width, self.height, self.rotation).0);
        let index = y as usize * row_bytes + (x / 2) as usize;
        (index, if x.is_multiple_of(2) { 4 } else { 0 })
    }
}

fn native_size(width: u32, height: u32, rotation: Rotation) -> (u32, u32) {
    if rotation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    }
}

fn row_bytes(width: u32) -> usize {
    width.div_ceil(2) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_panel_ids() {
        for panel in Panel::ALL {
            assert_eq!(panel.id().parse::<Panel>().unwrap(), panel);
        }
        assert!("5in65".parse::<Panel>().is_err());
    }

    #[test]
    fn frame_sizes_match_native_layouts() {
        assert_eq!(Panel::Spectra6In13_3.profile().frame_bytes(), 960_000);
        assert_eq!(Panel::Spectra6In7_3.profile().frame_bytes(), 192_000);
        assert_eq!(
            Panel::Spectra6In13_3.profile().orientation(),
            Orientation::Portrait
        );
    }

    #[test]
    fn first_pixel_goes_in_the_high_nibble() {
        let profile = Panel::Spectra6In7_3.profile();
        let mut frame = Frame::new(&profile, 0x1);
        assert!(frame.bytes.iter().all(|&byte| byte == 0x11));
        frame.set(0, 0, 0x3);
        frame.set(1, 0, 0x6);
        frame.set(2, 1, 0x5);
        assert_eq!(frame.bytes[0], 0x36);
        assert_eq!(frame.bytes[400 + 1], 0x51);
        assert_eq!(frame.code(0, 0), 0x3);
        assert_eq!(frame.code(1, 0), 0x6);
        assert_eq!(frame.code(2, 1), 0x5);
    }

    #[test]
    fn rotation_keeps_the_native_layout() {
        let native = Panel::Spectra6In13_3.profile();
        let landscape = native.rotated(Rotation::Clockwise);
        assert_eq!((landscape.width, landscape.height), (1600, 1200));
        assert_eq!(landscape.native_size(), (1200, 1600));
        assert_eq!(landscape.orientation(), Orientation::Landscape);
        assert_eq!(landscape.frame_bytes(), native.frame_bytes());
        assert_eq!(landscape.rotated(Rotation::None), native);

        let mut clockwise = Frame::new(&landscape, 0x1);
        clockwise.set(0, 0, 0x3);
        clockwise.set(1599, 1199, 0x5);
        assert_eq!(clockwise.bytes[599], 0x13);
        assert_eq!(clockwise.bytes[1599 * 600], 0x51);
        assert_eq!(clockwise.code(0, 0), 0x3);
        assert_eq!(clockwise.code(1599, 1199), 0x5);

        let mut counter = Frame::new(&native.rotated(Rotation::CounterClockwise), 0x1);
        counter.set(0, 0, 0x3);
        assert_eq!(counter.bytes[1599 * 600], 0x31);
        assert_eq!(counter.code(0, 0), 0x3);
    }

    #[test]
    fn parses_rotations() {
        assert_eq!("0".parse::<Rotation>().unwrap(), Rotation::None);
        assert_eq!("90".parse::<Rotation>().unwrap(), Rotation::Clockwise);
        assert_eq!(
            "270".parse::<Rotation>().unwrap(),
            Rotation::CounterClockwise
        );
        assert!("180".parse::<Rotation>().is_err());
    }

    #[test]
    fn adapted_white_is_neutral() {
        let profile = Panel::Spectra6In13_3.profile();
        let white = profile.index_of(Ink::White).unwrap();
        let rgb = profile.adapted_palette()[white].0;
        for channel in rgb {
            assert!((channel - 1.0).abs() < 1e-4, "{rgb:?}");
        }
        assert_eq!(profile.preview_rgb(profile.code(white)), [255, 255, 255]);
    }
}
