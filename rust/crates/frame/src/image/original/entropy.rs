use super::{
    JpegError,
    canvas::CanvasBuilder,
    idct::{Block, Idct},
    markers::{Component, Frame, Input},
};

const LOOKUP_BITS: u32 = 9;
const MAX_CODE_BITS: u32 = 16;
const MAX_DC_CATEGORY: u8 = 11;
const MAX_PADDING_BYTES: u32 = 64;
const MAX_PREDICTION: i32 = 1 << 16;

#[derive(Clone)]
pub(super) struct Huffman {
    lookup: [u16; 1 << LOOKUP_BITS],
    last_code: [i32; MAX_CODE_BITS as usize + 1],
    value_offset: [i32; MAX_CODE_BITS as usize + 1],
    values: [u8; 256],
}

impl Huffman {
    pub(super) fn new(counts: &[u8; 16], values: &[u8]) -> Result<Self, JpegError> {
        let mut table = Self {
            lookup: [0; 1 << LOOKUP_BITS],
            last_code: [-1; MAX_CODE_BITS as usize + 1],
            value_offset: [0; MAX_CODE_BITS as usize + 1],
            values: [0; 256],
        };
        table.values[..values.len()].copy_from_slice(values);
        let mut code = 0u32;
        let mut index = 0usize;
        for (length, &count) in (1..=MAX_CODE_BITS).zip(counts) {
            if count > 0 {
                table.value_offset[length as usize] = index as i32 - code as i32;
                for _ in 0..count {
                    if code >= 1 << length || index >= values.len() {
                        return Err(JpegError::Malformed("Huffman table"));
                    }
                    if length <= LOOKUP_BITS {
                        let spread = LOOKUP_BITS - length;
                        let first = (code << spread) as usize;
                        let entry = (length as u16) << 8 | u16::from(values[index]);
                        table.lookup[first..first + (1 << spread)].fill(entry);
                    }
                    code += 1;
                    index += 1;
                }
                table.last_code[length as usize] = code as i32 - 1;
            }
            code <<= 1;
        }
        Ok(table)
    }
}

struct Bits {
    value: u64,
    count: u32,
    marker: Option<u8>,
    padding: u32,
}

impl Bits {
    fn new() -> Self {
        Self {
            value: 0,
            count: 0,
            marker: None,
            padding: 0,
        }
    }

    fn fill(&mut self, input: &mut Input<'_>) -> Result<(), JpegError> {
        while self.count <= 56 {
            let byte = if self.marker.is_some() {
                self.padding += 1;
                if self.padding > MAX_PADDING_BYTES {
                    return Err(JpegError::Malformed("entropy-coded data ends early"));
                }
                0
            } else {
                match input.byte()? {
                    0xFF => {
                        let mut next = input.byte()?;
                        while next == 0xFF {
                            next = input.byte()?;
                        }
                        if next == 0 {
                            0xFF
                        } else {
                            self.marker = Some(next);
                            0
                        }
                    }
                    byte => byte,
                }
            };
            self.value = self.value << 8 | u64::from(byte);
            self.count += 8;
        }
        Ok(())
    }

    fn peek(&self, bits: u32) -> u32 {
        ((self.value >> (self.count - bits)) & ((1 << bits) - 1)) as u32
    }

    fn decode(&mut self, input: &mut Input<'_>, table: &Huffman) -> Result<u8, JpegError> {
        if self.count < MAX_CODE_BITS {
            self.fill(input)?;
        }
        let entry = table.lookup[self.peek(LOOKUP_BITS) as usize];
        if entry != 0 {
            self.count -= u32::from(entry >> 8);
            return Ok(entry as u8);
        }
        for length in LOOKUP_BITS + 1..=MAX_CODE_BITS {
            let code = self.peek(length) as i32;
            if code <= table.last_code[length as usize] {
                self.count -= length;
                let index = code + table.value_offset[length as usize];
                return usize::try_from(index)
                    .ok()
                    .and_then(|index| table.values.get(index).copied())
                    .ok_or(JpegError::Malformed("Huffman code"));
            }
        }
        Err(JpegError::Malformed("Huffman code"))
    }

    fn receive(&mut self, input: &mut Input<'_>, size: u8) -> Result<i32, JpegError> {
        let size = u32::from(size);
        if size == 0 {
            return Ok(0);
        }
        if self.count < size {
            self.fill(input)?;
        }
        let raw = self.peek(size) as i32;
        self.count -= size;
        Ok(if raw < 1 << (size - 1) {
            raw - (1 << size) + 1
        } else {
            raw
        })
    }

    fn skip(&mut self, input: &mut Input<'_>, size: u8) -> Result<(), JpegError> {
        let size = u32::from(size);
        if self.count < size {
            self.fill(input)?;
        }
        self.count -= size;
        Ok(())
    }

    fn restart(&mut self, input: &mut Input<'_>) -> Result<(), JpegError> {
        let marker = match self.marker.take() {
            Some(marker) => marker,
            None => input.marker()?,
        };
        if !(0xD0..=0xD7).contains(&marker) {
            return Err(JpegError::Malformed("missing restart marker"));
        }
        *self = Self::new();
        Ok(())
    }
}

struct Plane {
    horizontal: usize,
    vertical: usize,
    stride: usize,
    samples: Vec<u8>,
    width: usize,
    height: usize,
    weights: Block,
    prediction: i32,
}

pub(super) fn decode_scan(
    input: &mut Input<'_>,
    frame: &Frame,
    scale: usize,
    canvas: &mut CanvasBuilder,
) -> Result<(), JpegError> {
    let idct = Idct::new(scale);
    let columns = frame.mcu_columns() as usize;
    let mut planes: Vec<Plane> = frame
        .components
        .iter()
        .enumerate()
        .map(|(index, component)| {
            let (horizontal, vertical) =
                (component.horizontal as usize, component.vertical as usize);
            let stride = columns * horizontal * scale;
            let (width, height) = frame.scaled_size(index, scale as u32);
            Plane {
                horizontal,
                vertical,
                stride,
                samples: vec![0; stride * vertical * scale],
                width: width as usize,
                height: height as usize,
                weights: idct.weights(&component.quantization),
                prediction: 0,
            }
        })
        .collect();
    let mut bits = Bits::new();
    let mut coefficients = Block::default();
    let interval = frame.restart_interval as usize;
    let mut decoded = 0usize;
    for mcu_row in 0..frame.mcu_rows() as usize {
        for mcu_column in 0..columns {
            if interval > 0 && decoded > 0 && decoded.is_multiple_of(interval) {
                bits.restart(input)?;
                for plane in &mut planes {
                    plane.prediction = 0;
                }
            }
            for &index in &frame.scan_order {
                let component = &frame.components[index];
                let plane = &mut planes[index];
                for block_row in 0..plane.vertical {
                    for block_column in 0..plane.horizontal {
                        coefficients.clear(scale);
                        let detailed = decode_block(
                            input,
                            &mut bits,
                            component,
                            &idct,
                            plane,
                            &mut coefficients,
                        )?;
                        let x = (mcu_column * plane.horizontal + block_column) * scale;
                        let y = block_row * scale;
                        idct.inverse(
                            &coefficients,
                            detailed,
                            &mut plane.samples[y * plane.stride + x..],
                            plane.stride,
                        );
                    }
                }
            }
            decoded += 1;
        }
        for (index, plane) in planes.iter().enumerate() {
            let band = plane.vertical * scale;
            for offset in 0..band {
                let row = mcu_row * band + offset;
                if row < plane.height {
                    let start = offset * plane.stride;
                    canvas.push(index, row, &plane.samples[start..start + plane.width]);
                }
            }
        }
    }
    Ok(())
}

fn decode_block(
    input: &mut Input<'_>,
    bits: &mut Bits,
    component: &Component,
    idct: &Idct,
    plane: &mut Plane,
    coefficients: &mut Block,
) -> Result<bool, JpegError> {
    let category = bits.decode(input, &component.dc)?;
    if category > MAX_DC_CATEGORY {
        return Err(JpegError::Malformed("DC category"));
    }
    let difference = bits.receive(input, category)?;
    plane.prediction = (plane.prediction + difference).clamp(-MAX_PREDICTION, MAX_PREDICTION);
    coefficients.set(0, plane.prediction as f32 * plane.weights.get(0));
    let mut detailed = false;
    let mut position = 1;
    while position < 64 {
        let symbol = bits.decode(input, &component.ac)?;
        let (run, size) = (usize::from(symbol >> 4), symbol & 0x0F);
        if size == 0 {
            if run == 15 {
                position += 16;
                continue;
            }
            break;
        }
        position += run;
        if position > 63 {
            return Err(JpegError::Malformed("AC coefficient position"));
        }
        match idct.slot(position) {
            Some(slot) => {
                let value = bits.receive(input, size)?;
                coefficients.set(slot, value as f32 * plane.weights.get(slot));
                detailed = true;
            }
            None => bits.skip(input, size)?,
        }
        position += 1;
    }
    Ok(detailed)
}
