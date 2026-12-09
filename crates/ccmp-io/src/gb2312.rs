//! EUC-CN using the GB 2312 repertoire. The legacy GB2312 label in saved
//! comparisons continues to use the web-compatible GBK codec.

use std::sync::OnceLock;

pub(super) const NAME: &str = "EUC-CN";
const FIRST: u8 = 0xa1;
const LAST_LEAD: u8 = 0xf7;
const LAST_TRAIL: u8 = 0xfe;
const COLUMNS: usize = (LAST_TRAIL - FIRST + 1) as usize;

struct Tables {
    decode: Box<[[char; COLUMNS]]>,
    encode: Box<[u16]>,
}

// Assigned EUC-CN cells in the GB 2312 symbol and Han character rows.
// https://github.com/python/cpython/blob/v3.13.0/Modules/cjkcodecs/mappings_cn.h
fn assigned(lead: u8, trail: u8) -> bool {
    match lead {
        0xa1 | 0xa3 | 0xb0..=0xd6 | 0xd8..=0xf7 => true,
        0xa2 => matches!(trail, 0xb1..=0xe2 | 0xe5..=0xee | 0xf1..=0xfc),
        0xa4 => trail <= 0xf3,
        0xa5 => trail <= 0xf6,
        0xa6 => matches!(trail, 0xa1..=0xb8 | 0xc1..=0xd8),
        0xa7 => matches!(trail, 0xa1..=0xc1 | 0xd1..=0xf1),
        0xa8 => matches!(trail, 0xa1..=0xba | 0xc5..=0xe9),
        0xa9 => matches!(trail, 0xa4..=0xef),
        0xd7 => trail <= 0xf9,
        _ => false,
    }
}

fn character(bytes: [u8; 2]) -> Option<char> {
    match bytes {
        // These two positions have different Unicode values in GBK.
        [0xa1, 0xa4] => Some('\u{30fb}'),
        [0xa1, 0xaa] => Some('\u{2015}'),
        _ => {
            let mut units = [0; 2];
            let (encoding_rs::DecoderResult::InputEmpty, 2, 1) = encoding_rs::GBK
                .new_decoder_without_bom_handling()
                .decode_to_utf16_without_replacement(&bytes, &mut units, true)
            else {
                return None;
            };
            char::from_u32(u32::from(units[0]))
        }
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut decode = vec![['\0'; COLUMNS]; usize::from(LAST_LEAD - FIRST + 1)];
        let mut encode = vec![0; usize::from(u16::MAX) + 1];
        for lead in FIRST..=LAST_LEAD {
            for trail in FIRST..=LAST_TRAIL {
                if assigned(lead, trail)
                    && let Some(ch) = character([lead, trail])
                {
                    decode[usize::from(lead - FIRST)][usize::from(trail - FIRST)] = ch;
                    encode[ch as usize] = u16::from_be_bytes([lead, trail]);
                }
            }
        }
        Tables {
            decode: decode.into_boxed_slice(),
            encode: encode.into_boxed_slice(),
        }
    })
}

pub(super) fn decode(bytes: &[u8]) -> (String, bool) {
    if bytes.is_ascii() {
        return (std::str::from_utf8(bytes).expect("ASCII").to_owned(), false);
    }
    let decode = &tables().decode;
    let mut text = String::with_capacity(bytes.len() + bytes.len() / 2);
    let mut rest = bytes;
    let mut lossy = false;
    while let Some((&lead, tail)) = rest.split_first() {
        rest = tail;
        if lead.is_ascii() {
            text.push(char::from(lead));
        } else if let Some((&trail, after)) = tail.split_first()
            && let Some(&ch) = decode
                .get(usize::from(lead.wrapping_sub(FIRST)))
                .and_then(|row| row.get(usize::from(trail.wrapping_sub(FIRST))))
            && ch != '\0'
        {
            text.push(ch);
            rest = after;
        } else {
            // Consume only the invalid byte so following ASCII remains intact.
            text.push(char::REPLACEMENT_CHARACTER);
            lossy = true;
        }
    }
    (text, lossy)
}

pub(super) fn encode(text: &str) -> (Vec<u8>, bool) {
    if text.is_ascii() {
        return (text.as_bytes().to_vec(), false);
    }
    let encode = &tables().encode;
    let mut bytes = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii() {
            bytes.push(ch as u8);
        } else if let Some(&pair) = encode.get(ch as usize)
            && pair != 0
        {
            bytes.extend_from_slice(&pair.to_be_bytes());
        } else {
            return (Vec::new(), true);
        }
    }
    (bytes, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_assigned_cell_round_trips_with_the_reference_unicode_value() {
        let mut mapping = Vec::new();
        for lead in FIRST..=LAST_TRAIL {
            for trail in FIRST..=LAST_TRAIL {
                let bytes = [lead, trail];
                let (text, lossy) = decode(&bytes);
                if !lossy {
                    let mut chars = text.chars();
                    let ch = chars.next().unwrap();
                    assert!(chars.next().is_none());
                    assert_eq!(encode(&text), (bytes.to_vec(), false));
                    mapping.extend_from_slice(&bytes);
                    mapping.extend_from_slice(&(ch as u32).to_be_bytes());
                }
            }
        }
        // SHA-256 over ordered (two encoded bytes, big-endian Unicode scalar)
        // records from the CPython GB2312 codec.
        assert_eq!(mapping.len(), 7_445 * 6);
        assert_eq!(
            crate::fingerprint(&mapping),
            [
                0x2d, 0x68, 0x89, 0xc6, 0x13, 0x09, 0x2c, 0x79, 0xb7, 0x4f, 0x8b, 0x08, 0x2c, 0x34,
                0x83, 0x75, 0xcd, 0x36, 0x87, 0x9a, 0xd5, 0x11, 0x45, 0xf3, 0x15, 0x6e, 0x7b, 0x25,
                0x4d, 0x71, 0x59, 0x88
            ]
        );
    }
}
