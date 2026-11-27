use std::str::FromStr;

use crate::color::{self, Lab, LinearRgb};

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

const MONO_NOMINAL: [PaletteEntry; 2] = [
    entry(Ink::Black, 0b0, 16.0, 0.0, 0.0),
    entry(Ink::White, 0b1, 70.0, 0.0, 0.0),
];

const BWRY_NOMINAL: [PaletteEntry; 4] = [
    entry(Ink::Black, 0b00, 14.0, 2.0, -4.0),
    entry(Ink::White, 0b01, 66.0, -1.0, 2.0),
    entry(Ink::Yellow, 0b10, 63.0, -8.0, 62.0),
    entry(Ink::Red, 0b11, 29.0, 43.0, 29.0),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Packing {
    OneBit,
    TwoBit,
    FourBit,
}

impl Packing {
    pub fn bits_per_pixel(self) -> u32 {
        match self {
            Self::OneBit => 1,
            Self::TwoBit => 2,
            Self::FourBit => 4,
        }
    }

    pub fn row_bytes(self, width: u32) -> usize {
        (width * self.bits_per_pixel()).div_ceil(8) as usize
    }
}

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
    Mono4In26,
    Bwry2In9,
}

impl Panel {
    pub const ALL: [Self; 4] = [
        Self::Spectra6In13_3,
        Self::Spectra6In7_3,
        Self::Mono4In26,
        Self::Bwry2In9,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Spectra6In13_3 => "13in3",
            Self::Spectra6In7_3 => "7in3",
            Self::Mono4In26 => "4in26",
            Self::Bwry2In9 => "2in9",
        }
    }

    pub fn profile(self) -> PanelProfile {
        let (width, height, packing, palette): (u32, u32, Packing, &[PaletteEntry]) = match self {
            Self::Spectra6In13_3 => (1200, 1600, Packing::FourBit, &SPECTRA6_DATASHEET),
            Self::Spectra6In7_3 => (800, 480, Packing::FourBit, &SPECTRA6_DATASHEET),
            Self::Mono4In26 => (800, 480, Packing::OneBit, &MONO_NOMINAL),
            Self::Bwry2In9 => (128, 296, Packing::TwoBit, &BWRY_NOMINAL),
        };
        PanelProfile::new(width, height, packing, palette.to_vec())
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
    pub packing: Packing,
    pub rotation: Rotation,
    palette: Vec<PaletteEntry>,
    adapted: Vec<LinearRgb>,
}

impl PanelProfile {
    pub fn new(width: u32, height: u32, packing: Packing, palette: Vec<PaletteEntry>) -> Self {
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
            packing,
            rotation: Rotation::None,
            palette,
            adapted,
        }
    }

    pub fn with_palette(&self, palette: Vec<PaletteEntry>) -> Self {
        let (width, height) = self.native_size();
        Self::new(width, height, self.packing, palette).rotated(self.rotation)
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

    pub fn native_size(&self) -> (u32, u32) {
        native_size(self.width, self.height, self.rotation)
    }

    pub fn palette(&self) -> &[PaletteEntry] {
        &self.palette
    }

    pub fn orientation(&self) -> Orientation {
        Orientation::of(self.width, self.height)
    }

    pub fn frame_bytes(&self) -> usize {
        let (width, height) = self.native_size();
        self.packing.row_bytes(width) * height as usize
    }

    pub fn preview_rgb(&self, code: u8) -> [u8; 3] {
        self.palette
            .iter()
            .zip(&self.adapted)
            .find(|(entry, _)| entry.code == code)
            .map_or([255, 0, 255], |(_, color)| color.to_srgb8())
    }

    pub(crate) fn adapted_palette(&self) -> &[LinearRgb] {
        &self.adapted
    }

    pub(crate) fn code(&self, index: usize) -> u8 {
        self.palette[index].code
    }

    pub(crate) fn index_of(&self, ink: Ink) -> Option<usize> {
        self.palette.iter().position(|entry| entry.ink == ink)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub packing: Packing,
    pub rotation: Rotation,
    pub bytes: Vec<u8>,
}

impl Frame {
    pub fn new(profile: &PanelProfile, fill_code: u8) -> Self {
        let bits = profile.packing.bits_per_pixel();
        let mut byte = 0u8;
        for slot in 0..8 / bits {
            byte |= (fill_code & mask(bits)) << (8 - bits * (slot + 1));
        }
        Self {
            width: profile.width,
            height: profile.height,
            packing: profile.packing,
            rotation: profile.rotation,
            bytes: vec![byte; profile.frame_bytes()],
        }
    }

    pub fn native_size(&self) -> (u32, u32) {
        native_size(self.width, self.height, self.rotation)
    }

    pub fn row_bytes(&self) -> usize {
        self.packing.row_bytes(self.native_size().0)
    }

    pub fn row(&self, y: u32) -> &[u8] {
        let start = y as usize * self.row_bytes();
        &self.bytes[start..start + self.row_bytes()]
    }

    pub fn code(&self, x: u32, y: u32) -> u8 {
        let (index, shift) = self.position(x, y);
        (self.bytes[index] >> shift) & mask(self.packing.bits_per_pixel())
    }

    pub fn set(&mut self, x: u32, y: u32, code: u8) {
        let bits = self.packing.bits_per_pixel();
        let (index, shift) = self.position(x, y);
        let byte = &mut self.bytes[index];
        *byte = (*byte & !(mask(bits) << shift)) | ((code & mask(bits)) << shift);
    }

    fn position(&self, x: u32, y: u32) -> (usize, u32) {
        let (x, y) = match self.rotation {
            Rotation::None => (x, y),
            Rotation::Clockwise => (self.height - 1 - y, x),
            Rotation::CounterClockwise => (y, self.width - 1 - x),
        };
        let bits = self.packing.bits_per_pixel();
        let per_byte = 8 / bits;
        let index = y as usize * self.row_bytes() + (x / per_byte) as usize;
        (index, 8 - bits * (x % per_byte + 1))
    }
}

fn native_size(width: u32, height: u32, rotation: Rotation) -> (u32, u32) {
    if rotation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    }
}

fn mask(bits: u32) -> u8 {
    ((1u16 << bits) - 1) as u8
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
        assert_eq!(Panel::Mono4In26.profile().frame_bytes(), 48_000);
        assert_eq!(Panel::Bwry2In9.profile().frame_bytes(), 9_472);
        assert_eq!(
            Panel::Spectra6In13_3.profile().orientation(),
            Orientation::Portrait
        );
    }

    #[test]
    fn four_bit_packing_puts_first_pixel_in_high_nibble() {
        let profile = Panel::Spectra6In7_3.profile();
        let mut frame = Frame::new(&profile, 0x1);
        assert!(frame.bytes.iter().all(|&byte| byte == 0x11));
        frame.set(0, 0, 0x3);
        frame.set(1, 0, 0x6);
        frame.set(2, 1, 0x5);
        assert_eq!(frame.bytes[0], 0x36);
        assert_eq!(frame.row(1)[1], 0x51);
        assert_eq!(frame.code(0, 0), 0x3);
        assert_eq!(frame.code(1, 0), 0x6);
        assert_eq!(frame.code(2, 1), 0x5);
    }

    #[test]
    fn one_and_two_bit_packing_are_msb_first() {
        let mut mono = Frame::new(&Panel::Mono4In26.profile(), 0);
        mono.set(0, 0, 1);
        mono.set(7, 0, 1);
        mono.set(8, 0, 1);
        assert_eq!(&mono.bytes[..2], &[0b1000_0001, 0b1000_0000]);

        let mut bwry = Frame::new(&Panel::Bwry2In9.profile(), 0b01);
        assert_eq!(bwry.bytes[0], 0b0101_0101);
        bwry.set(0, 0, 0b11);
        bwry.set(3, 0, 0b10);
        assert_eq!(bwry.bytes[0], 0b1101_0110);
        assert_eq!(bwry.code(3, 0), 0b10);
        assert_eq!(bwry.row_bytes(), 32);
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
        assert_eq!(landscape.with_palette(native.palette().to_vec()), landscape);

        let mut clockwise = Frame::new(&landscape, 0x1);
        clockwise.set(0, 0, 0x3);
        clockwise.set(1599, 1199, 0x5);
        assert_eq!(clockwise.row_bytes(), 600);
        assert_eq!(clockwise.bytes[599], 0x13);
        assert_eq!(clockwise.row(1599)[0], 0x51);
        assert_eq!(clockwise.code(0, 0), 0x3);
        assert_eq!(clockwise.code(1599, 1199), 0x5);

        let mut counter = Frame::new(&native.rotated(Rotation::CounterClockwise), 0x1);
        counter.set(0, 0, 0x3);
        assert_eq!(counter.row(1599)[0], 0x31);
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
        for panel in Panel::ALL {
            let profile = panel.profile();
            let white = profile.index_of(Ink::White).unwrap();
            let rgb = profile.adapted_palette()[white].0;
            for channel in rgb {
                assert!((channel - 1.0).abs() < 1e-4, "{panel:?} {rgb:?}");
            }
            assert_eq!(profile.preview_rgb(profile.code(white)), [255, 255, 255]);
        }
    }
}
