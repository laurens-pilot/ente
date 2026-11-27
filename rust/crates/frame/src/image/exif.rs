use super::source::ExifOrientation;

const ORIENTATION_TAG: u16 = 0x0112;
const SHORT_TYPE: u16 = 3;
const IFD_ENTRY_BYTES: usize = 12;

pub(super) fn orientation(tiff: &[u8]) -> Option<ExifOrientation> {
    let big_endian = match tiff.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let read_u16 = |offset: usize| -> Option<u16> {
        let bytes: [u8; 2] = tiff.get(offset..offset + 2)?.try_into().ok()?;
        Some(if big_endian {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        let bytes: [u8; 4] = tiff.get(offset..offset + 4)?.try_into().ok()?;
        Some(if big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    };
    if read_u16(2)? != 42 {
        return None;
    }
    let ifd = usize::try_from(read_u32(4)?).ok()?;
    let entries = usize::from(read_u16(ifd)?);
    (0..entries)
        .map(|index| ifd + 2 + index * IFD_ENTRY_BYTES)
        .find(|&entry| read_u16(entry) == Some(ORIENTATION_TAG))
        .filter(|&entry| read_u16(entry + 2) == Some(SHORT_TYPE))
        .and_then(|entry| read_u16(entry + 8))
        .and_then(ExifOrientation::from_tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff(little_endian: bool, value: u16) -> Vec<u8> {
        let u16_bytes = |v: u16| {
            if little_endian {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let mut bytes = if little_endian {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        bytes.extend_from_slice(&u16_bytes(42));
        bytes.extend_from_slice(&if little_endian {
            8u32.to_le_bytes()
        } else {
            8u32.to_be_bytes()
        });
        bytes.extend_from_slice(&u16_bytes(2));
        for (tag, kind, count_and_value) in [
            (0x0100u16, 4u16, [0u8; 8]),
            (ORIENTATION_TAG, SHORT_TYPE, [0; 8]),
        ] {
            bytes.extend_from_slice(&u16_bytes(tag));
            bytes.extend_from_slice(&u16_bytes(kind));
            let mut rest = count_and_value;
            if tag == ORIENTATION_TAG {
                rest[..4].copy_from_slice(&if little_endian {
                    1u32.to_le_bytes()
                } else {
                    1u32.to_be_bytes()
                });
                rest[4..6].copy_from_slice(&u16_bytes(value));
            }
            bytes.extend_from_slice(&rest);
        }
        bytes
    }

    #[test]
    fn reads_both_byte_orders() {
        assert_eq!(
            orientation(&tiff(true, 8)),
            Some(ExifOrientation::Rotate270)
        );
        assert_eq!(
            orientation(&tiff(false, 3)),
            Some(ExifOrientation::Rotate180)
        );
    }

    #[test]
    fn ignores_malformed_data() {
        assert_eq!(orientation(b""), None);
        assert_eq!(orientation(b"XX\0\x2a"), None);
        assert_eq!(orientation(&tiff(true, 9)), None);
        let mut truncated = tiff(false, 6);
        truncated.truncate(20);
        assert_eq!(orientation(&truncated), None);
    }
}
