use std::io::{ErrorKind, Read};

use super::{
    JpegError, MAX_ORIGINAL_DIMENSION, MAX_ORIGINAL_PIXELS, entropy::Huffman, zigzag::NATURAL_ORDER,
};
use crate::image::{ExifOrientation, exif};

const INPUT_BYTES: usize = 8 * 1024;
const TABLE_SLOTS: usize = 4;
const MAX_BLOCKS_PER_MCU: u32 = 10;
const EXIF_PREFIX: &[u8; 6] = b"Exif\0\0";
const ADOBE_PREFIX: &[u8; 5] = b"Adobe";
const ADOBE_SEGMENT_BYTES: usize = 12;

pub(super) struct Input<'a> {
    reader: &'a mut dyn Read,
    buffer: Box<[u8]>,
    start: usize,
    end: usize,
}

impl<'a> Input<'a> {
    pub(super) fn new(reader: &'a mut dyn Read) -> Self {
        Self {
            reader,
            buffer: vec![0; INPUT_BYTES].into_boxed_slice(),
            start: 0,
            end: 0,
        }
    }

    pub(super) fn byte(&mut self) -> Result<u8, JpegError> {
        if self.start == self.end {
            self.refill()?;
        }
        let byte = self.buffer[self.start];
        self.start += 1;
        Ok(byte)
    }

    pub(super) fn marker(&mut self) -> Result<u8, JpegError> {
        if self.byte()? != 0xFF {
            return Err(JpegError::Malformed("expected a marker"));
        }
        let mut code = self.byte()?;
        while code == 0xFF {
            code = self.byte()?;
        }
        Ok(code)
    }

    fn refill(&mut self) -> Result<(), JpegError> {
        loop {
            match self.reader.read(&mut self.buffer) {
                Ok(0) => return Err(JpegError::Truncated),
                Ok(count) => {
                    self.start = 0;
                    self.end = count;
                    return Ok(());
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn word(&mut self) -> Result<u16, JpegError> {
        Ok(u16::from_be_bytes([self.byte()?, self.byte()?]))
    }

    fn fill(&mut self, out: &mut [u8]) -> Result<(), JpegError> {
        for byte in out {
            *byte = self.byte()?;
        }
        Ok(())
    }

    fn skip(&mut self, mut count: usize) -> Result<(), JpegError> {
        while count > 0 {
            if self.start == self.end {
                self.refill()?;
            }
            let step = count.min(self.end - self.start);
            self.start += step;
            count -= step;
        }
        Ok(())
    }

    fn segment_length(&mut self) -> Result<usize, JpegError> {
        usize::from(self.word()?)
            .checked_sub(2)
            .ok_or(JpegError::Malformed("segment length"))
    }
}

pub(super) struct Component {
    pub(super) horizontal: u32,
    pub(super) vertical: u32,
    pub(super) quantization: [u16; 64],
    pub(super) dc: Box<Huffman>,
    pub(super) ac: Box<Huffman>,
}

pub(super) struct Frame {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) orientation: ExifOrientation,
    pub(super) restart_interval: u32,
    pub(super) components: Vec<Component>,
    pub(super) scan_order: Vec<usize>,
}

impl Frame {
    pub(super) fn max_horizontal(&self) -> u32 {
        self.components
            .iter()
            .map(|component| component.horizontal)
            .max()
            .unwrap_or(1)
    }

    pub(super) fn max_vertical(&self) -> u32 {
        self.components
            .iter()
            .map(|component| component.vertical)
            .max()
            .unwrap_or(1)
    }

    pub(super) fn mcu_columns(&self) -> u32 {
        self.width.div_ceil(8 * self.max_horizontal())
    }

    pub(super) fn mcu_rows(&self) -> u32 {
        self.height.div_ceil(8 * self.max_vertical())
    }

    pub(super) fn scaled_size(&self, index: usize, scale: u32) -> (u32, u32) {
        let component = &self.components[index];
        let width = (self.width * component.horizontal).div_ceil(self.max_horizontal());
        let height = (self.height * component.vertical).div_ceil(self.max_vertical());
        ((width * scale).div_ceil(8), (height * scale).div_ceil(8))
    }
}

struct FrameHeader {
    width: u32,
    height: u32,
    components: Vec<ComponentHeader>,
}

struct ComponentHeader {
    id: u8,
    horizontal: u32,
    vertical: u32,
    quantization: usize,
}

#[derive(Default)]
struct Tables {
    quantization: [Option<[u16; 64]>; TABLE_SLOTS],
    dc: [Option<Box<Huffman>>; TABLE_SLOTS],
    ac: [Option<Box<Huffman>>; TABLE_SLOTS],
}

pub(super) fn read_header(input: &mut Input<'_>) -> Result<Frame, JpegError> {
    if input.byte()? != 0xFF || input.byte()? != 0xD8 {
        return Err(JpegError::NotJpeg);
    }
    let mut tables = Tables::default();
    let mut header = None;
    let mut restart_interval = 0;
    let mut orientation = None;
    let mut adobe_transform = None;
    loop {
        match input.marker()? {
            0xC0 | 0xC1 => {
                if header.is_some() {
                    return Err(JpegError::Malformed("more than one frame"));
                }
                header = Some(read_frame(input)?);
            }
            0xC2 | 0xC6 | 0xCA | 0xCE => return Err(JpegError::Progressive),
            0xC3 | 0xC5 | 0xC7 | 0xC9 | 0xCB | 0xCD | 0xCF => {
                return Err(JpegError::Unsupported("coding process"));
            }
            0xCC => return Err(JpegError::Unsupported("arithmetic coding")),
            0xC4 => read_huffman_tables(input, &mut tables)?,
            0xDB => read_quantization_tables(input, &mut tables)?,
            0xDD => {
                if input.segment_length()? != 2 {
                    return Err(JpegError::Malformed("restart interval length"));
                }
                restart_interval = u32::from(input.word()?);
            }
            0xDE | 0xDF => return Err(JpegError::Unsupported("hierarchical coding")),
            0xDC => return Err(JpegError::Unsupported("DNL marker")),
            0xE1 => {
                let exif = read_exif(input)?;
                if orientation.is_none() {
                    orientation = exif;
                }
            }
            0xEE => adobe_transform = read_adobe(input)?.or(adobe_transform),
            0xDA => {
                let header = header.ok_or(JpegError::Malformed("scan before frame"))?;
                if header.components.len() == 3
                    && (adobe_transform == Some(0)
                        || header
                            .components
                            .iter()
                            .map(|component| component.id)
                            .eq(*b"RGB"))
                {
                    return Err(JpegError::Unsupported("RGB colour"));
                }
                let scan_order = read_scan(input, &header)?;
                return assemble(
                    header,
                    scan_order,
                    tables,
                    restart_interval,
                    orientation.unwrap_or_default(),
                );
            }
            0xD0..=0xD9 => return Err(JpegError::Malformed("unexpected marker")),
            0x01 => {}
            _ => {
                let length = input.segment_length()?;
                input.skip(length)?;
            }
        }
    }
}

fn read_frame(input: &mut Input<'_>) -> Result<FrameHeader, JpegError> {
    let length = input.segment_length()?;
    if input.byte()? != 8 {
        return Err(JpegError::Unsupported("sample precision"));
    }
    let height = u32::from(input.word()?);
    let width = u32::from(input.word()?);
    let count = usize::from(input.byte()?);
    if length != 6 + 3 * count {
        return Err(JpegError::Malformed("frame header length"));
    }
    if count != 1 && count != 3 {
        return Err(JpegError::Unsupported("component count"));
    }
    if height == 0 {
        return Err(JpegError::Unsupported("height defined by DNL"));
    }
    if width == 0 {
        return Err(JpegError::Malformed("zero width"));
    }
    if width > MAX_ORIGINAL_DIMENSION
        || height > MAX_ORIGINAL_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_ORIGINAL_PIXELS
    {
        return Err(JpegError::TooLarge { width, height });
    }
    let mut components: Vec<ComponentHeader> = Vec::with_capacity(count);
    for _ in 0..count {
        let id = input.byte()?;
        let sampling = input.byte()?;
        let quantization = usize::from(input.byte()?);
        let (horizontal, vertical) = (u32::from(sampling >> 4), u32::from(sampling & 0x0F));
        if !(1..=4).contains(&horizontal) || !(1..=4).contains(&vertical) {
            return Err(JpegError::Malformed("sampling factor"));
        }
        if quantization >= TABLE_SLOTS {
            return Err(JpegError::Malformed("quantization table selector"));
        }
        if components.iter().any(|component| component.id == id) {
            return Err(JpegError::Malformed("duplicate component"));
        }
        components.push(ComponentHeader {
            id,
            horizontal,
            vertical,
            quantization,
        });
    }
    if count == 1 {
        components[0].horizontal = 1;
        components[0].vertical = 1;
    }
    let blocks: u32 = components
        .iter()
        .map(|component| component.horizontal * component.vertical)
        .sum();
    if blocks > MAX_BLOCKS_PER_MCU {
        return Err(JpegError::Malformed("too many blocks per MCU"));
    }
    Ok(FrameHeader {
        width,
        height,
        components,
    })
}

fn read_quantization_tables(input: &mut Input<'_>, tables: &mut Tables) -> Result<(), JpegError> {
    let mut remaining = input.segment_length()?;
    while remaining > 0 {
        let selector = input.byte()?;
        let (precision, slot) = (selector >> 4, usize::from(selector & 0x0F));
        let size = match precision {
            0 => 64,
            1 => 128,
            _ => return Err(JpegError::Malformed("quantization precision")),
        };
        if slot >= TABLE_SLOTS || remaining < 1 + size {
            return Err(JpegError::Malformed("quantization table"));
        }
        let mut table = [0u16; 64];
        for &position in &NATURAL_ORDER {
            table[usize::from(position)] = if precision == 0 {
                u16::from(input.byte()?)
            } else {
                input.word()?
            };
        }
        tables.quantization[slot] = Some(table);
        remaining -= 1 + size;
    }
    Ok(())
}

fn read_huffman_tables(input: &mut Input<'_>, tables: &mut Tables) -> Result<(), JpegError> {
    let mut remaining = input.segment_length()?;
    while remaining > 0 {
        let selector = input.byte()?;
        let (class, slot) = (selector >> 4, usize::from(selector & 0x0F));
        if class > 1 || slot >= TABLE_SLOTS || remaining < 17 {
            return Err(JpegError::Malformed("Huffman table selector"));
        }
        let mut counts = [0u8; 16];
        input.fill(&mut counts)?;
        let total: usize = counts.iter().map(|&count| usize::from(count)).sum();
        if total > 256 || remaining < 17 + total {
            return Err(JpegError::Malformed("Huffman table size"));
        }
        let mut values = [0u8; 256];
        input.fill(&mut values[..total])?;
        let table = Box::new(Huffman::new(&counts, &values[..total])?);
        if class == 0 {
            tables.dc[slot] = Some(table);
        } else {
            tables.ac[slot] = Some(table);
        }
        remaining -= 17 + total;
    }
    Ok(())
}

fn read_exif(input: &mut Input<'_>) -> Result<Option<ExifOrientation>, JpegError> {
    let length = input.segment_length()?;
    if length < EXIF_PREFIX.len() {
        input.skip(length)?;
        return Ok(None);
    }
    let mut prefix = [0u8; 6];
    input.fill(&mut prefix)?;
    let mut tiff = vec![0; length - prefix.len()];
    if &prefix != EXIF_PREFIX {
        input.skip(tiff.len())?;
        return Ok(None);
    }
    input.fill(&mut tiff)?;
    Ok(exif::orientation(&tiff))
}

fn read_adobe(input: &mut Input<'_>) -> Result<Option<u8>, JpegError> {
    let length = input.segment_length()?;
    if length < ADOBE_SEGMENT_BYTES {
        input.skip(length)?;
        return Ok(None);
    }
    let mut segment = [0u8; ADOBE_SEGMENT_BYTES];
    input.fill(&mut segment)?;
    input.skip(length - ADOBE_SEGMENT_BYTES)?;
    Ok(segment
        .starts_with(ADOBE_PREFIX)
        .then_some(segment[ADOBE_SEGMENT_BYTES - 1]))
}

fn read_scan(
    input: &mut Input<'_>,
    header: &FrameHeader,
) -> Result<Vec<(usize, usize, usize)>, JpegError> {
    let length = input.segment_length()?;
    let count = usize::from(input.byte()?);
    if length != 4 + 2 * count || count == 0 {
        return Err(JpegError::Malformed("scan header length"));
    }
    let mut order: Vec<(usize, usize, usize)> = Vec::with_capacity(count);
    for _ in 0..count {
        let id = input.byte()?;
        let selectors = input.byte()?;
        let index = header
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(JpegError::Malformed("scan component"))?;
        if order.iter().any(|&(seen, _, _)| seen == index) {
            return Err(JpegError::Malformed("duplicate scan component"));
        }
        order.push((
            index,
            usize::from(selectors >> 4),
            usize::from(selectors & 0x0F),
        ));
    }
    let spectral_start = input.byte()?;
    let spectral_end = input.byte()?;
    let approximation = input.byte()?;
    if spectral_start != 0 || spectral_end != 63 || approximation != 0 {
        return Err(JpegError::Malformed("sequential scan parameters"));
    }
    if count != header.components.len() {
        return Err(JpegError::Unsupported("components in separate scans"));
    }
    Ok(order)
}

fn assemble(
    header: FrameHeader,
    scan: Vec<(usize, usize, usize)>,
    tables: Tables,
    restart_interval: u32,
    orientation: ExifOrientation,
) -> Result<Frame, JpegError> {
    let mut selected = Vec::with_capacity(header.components.len());
    for (index, component) in header.components.iter().enumerate() {
        let &(_, dc, ac) = scan
            .iter()
            .find(|(scanned, _, _)| *scanned == index)
            .ok_or(JpegError::Malformed("scan component"))?;
        selected.push(Component {
            horizontal: component.horizontal,
            vertical: component.vertical,
            quantization: tables
                .quantization
                .get(component.quantization)
                .copied()
                .flatten()
                .ok_or(JpegError::Malformed("missing table"))?,
            dc: tables
                .dc
                .get(dc)
                .and_then(Option::clone)
                .ok_or(JpegError::Malformed("missing table"))?,
            ac: tables
                .ac
                .get(ac)
                .and_then(Option::clone)
                .ok_or(JpegError::Malformed("missing table"))?,
        });
    }
    Ok(Frame {
        width: header.width,
        height: header.height,
        orientation,
        restart_interval,
        components: selected,
        scan_order: scan.into_iter().map(|(index, _, _)| index).collect(),
    })
}
