//! Nintendo LZ11, translated from bannertool's MIT-licensed lz11.cpp.
//! The hash index only skips candidates that cannot produce a three-byte match;
//! tie selection and encoded output match the original oldest-candidate search.
use anyhow::{Result, bail, ensure};
use std::collections::{HashMap, VecDeque};

pub fn compress(input: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        input.len() <= 0xff_ffff,
        "LZ11 input exceeds 16 MiB minus one byte"
    );
    let size = input.len() as u32;
    let mut output = vec![0x11, size as u8, (size >> 8) as u8, (size >> 16) as u8];
    let mut index: HashMap<[u8; 3], VecDeque<usize>> = HashMap::new();
    let mut at = 0;
    let mut indexed = 0;
    while at < input.len() {
        let flags_at = output.len();
        output.push(0);
        for bit in (0..8).rev() {
            if at == input.len() {
                break;
            }
            while indexed < at {
                if indexed >= 0x1000 {
                    let old = indexed - 0x1000;
                    let key: [u8; 3] = input[old..old + 3].try_into()?;
                    let empty = if let Some(positions) = index.get_mut(&key) {
                        positions.pop_front();
                        positions.is_empty()
                    } else {
                        false
                    };
                    if empty {
                        index.remove(&key);
                    }
                }
                if indexed + 3 <= input.len() {
                    let key = input[indexed..indexed + 3].try_into()?;
                    index.entry(key).or_default().push_back(indexed);
                }
                indexed += 1;
            }
            let max = (input.len() - at).min(0x10110);
            let mut length = 0;
            let mut displacement = 0;
            if max >= 3 {
                let key: [u8; 3] = input[at..at + 3].try_into()?;
                if let Some(candidates) = index.get_mut(&key) {
                    while candidates
                        .front()
                        .is_some_and(|p| *p < at.saturating_sub(0x1000))
                    {
                        candidates.pop_front();
                    }
                    for &candidate in candidates.iter() {
                        // Upstream intentionally omits the last old byte (distance 1).
                        if candidate + 1 >= at {
                            continue;
                        }
                        let mut found = 3;
                        while found < max && input[candidate + found] == input[at + found] {
                            found += 1;
                        }
                        if found > length {
                            length = found;
                            displacement = at - candidate;
                            if found == max {
                                break;
                            }
                        }
                    }
                }
            }
            if length < 3 {
                output.push(input[at]);
                at += 1;
            } else {
                output[flags_at] |= 1 << bit;
                let disp = displacement - 1;
                if length > 0x110 {
                    let n = length - 0x111;
                    output.push(0x10 | ((n >> 12) & 15) as u8);
                    output.push((n >> 4) as u8);
                    output.push(((n & 15) << 4) as u8 | (disp >> 8) as u8);
                } else if length > 0x10 {
                    let n = length - 0x11;
                    output.push((n >> 4) as u8);
                    output.push(((n & 15) << 4) as u8 | (disp >> 8) as u8);
                } else {
                    output.push(((length - 1) << 4) as u8 | (disp >> 8) as u8);
                }
                output.push(disp as u8);
                at += length;
            }
        }
    }
    output.resize((output.len() + 3) & !3, 0);
    Ok(output)
}

pub fn decompress(input: &[u8]) -> Result<Vec<u8>> {
    ensure!(input.len() >= 4 && input[0] == 0x11, "Missing LZ11 header");
    let mut expected = input[1] as usize | (input[2] as usize) << 8 | (input[3] as usize) << 16;
    let mut pos = 4;
    if expected == 0 && input.len() >= 8 {
        expected = u32::from_le_bytes(input[4..8].try_into()?) as usize;
        pos = 8;
    }
    ensure!(
        expected <= 0x100_0000,
        "LZ11 expanded data exceeds the supported limit"
    );
    let mut out = Vec::with_capacity(expected);
    while out.len() < expected {
        let flags = next(input, &mut pos)?;
        for bit in (0..8).rev() {
            if out.len() == expected {
                break;
            }
            if flags & (1 << bit) == 0 {
                out.push(next(input, &mut pos)?);
                continue;
            }
            let first = next(input, &mut pos)? as usize;
            let second = next(input, &mut pos)? as usize;
            let (length, displacement) = match first >> 4 {
                0 => {
                    let third = next(input, &mut pos)? as usize;
                    (
                        ((first & 15) << 4 | second >> 4) + 0x11,
                        ((second & 15) << 8 | third) + 1,
                    )
                }
                1 => {
                    let third = next(input, &mut pos)? as usize;
                    let fourth = next(input, &mut pos)? as usize;
                    (
                        ((first & 15) << 12 | second << 4 | third >> 4) + 0x111,
                        ((third & 15) << 8 | fourth) + 1,
                    )
                }
                n => (n + 1, ((first & 15) << 8 | second) + 1),
            };
            ensure!(
                displacement <= out.len(),
                "LZ11 back-reference precedes the output"
            );
            ensure!(
                out.len() + length <= expected,
                "LZ11 match exceeds its declared size"
            );
            for _ in 0..length {
                out.push(out[out.len() - displacement]);
            }
        }
    }
    Ok(out)
}
fn next(input: &[u8], pos: &mut usize) -> Result<u8> {
    let Some(&byte) = input.get(*pos) else {
        bail!("Truncated LZ11 stream");
    };
    *pos += 1;
    Ok(byte)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_short_medium_long_and_sliding_window() {
        for input in [
            vec![],
            b"abcabcabcabc123abcabcabc".to_vec(),
            vec![42; 0x20230],
            (0..20000).map(|n| (n * 31 % 251) as u8).collect(),
        ] {
            assert_eq!(decompress(&compress(&input).unwrap()).unwrap(), input);
        }
    }
    #[test]
    fn malformed_match_is_rejected() {
        assert!(decompress(&[0x11, 3, 0, 0, 0x80, 0x20, 0]).is_err());
        assert!(decompress(&[0x11, 4, 0, 0, 0]).is_err());
    }
}
