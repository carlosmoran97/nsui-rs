use anyhow::{Result, bail, ensure};

/// IPS with RLE and optional final truncation. Bounds checks prevent malformed patches
/// from allocating unbounded memory or silently producing a corrupt ROM.
pub fn apply_ips(input: &[u8], patch: &[u8], limit: usize) -> Result<Vec<u8>> {
    ensure!(
        patch.starts_with(b"PATCH"),
        "Not an IPS patch (missing PATCH header)"
    );
    let mut out = input.to_vec();
    let mut pos = 5;
    loop {
        let offset = patch
            .get(pos..pos + 3)
            .ok_or_else(|| anyhow::anyhow!("Truncated IPS record"))?;
        pos += 3;
        if offset == b"EOF" {
            break;
        }
        let offset = be24(offset);
        let size = patch
            .get(pos..pos + 2)
            .ok_or_else(|| anyhow::anyhow!("Missing IPS length"))?;
        pos += 2;
        let size = u16::from_be_bytes([size[0], size[1]]) as usize;
        let (size, rle) = if size == 0 {
            let r = patch
                .get(pos..pos + 3)
                .ok_or_else(|| anyhow::anyhow!("Truncated IPS RLE"))?;
            pos += 3;
            (u16::from_be_bytes([r[0], r[1]]) as usize, Some(r[2]))
        } else {
            (size, None)
        };
        let end = offset
            .checked_add(size)
            .ok_or_else(|| anyhow::anyhow!("IPS offset overflow"))?;
        ensure!(end <= limit, "IPS exceeds the supported ROM size");
        if out.len() < end {
            out.resize(end, 0);
        }
        if let Some(byte) = rle {
            out[offset..end].fill(byte);
        } else {
            let bytes = patch
                .get(pos..pos + size)
                .ok_or_else(|| anyhow::anyhow!("Truncated IPS data"))?;
            out[offset..end].copy_from_slice(bytes);
            pos += size;
        }
    }
    match patch.len() - pos {
        0 => {}
        3 => {
            let size = be24(&patch[pos..]);
            ensure!(size <= limit, "IPS final size exceeds limit");
            out.resize(size, 0);
        }
        _ => bail!("Unexpected bytes after IPS EOF"),
    }
    Ok(out)
}
fn be24(b: &[u8]) -> usize {
    (b[0] as usize) << 16 | (b[1] as usize) << 8 | b[2] as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_rle_expand_truncate() {
        let patch = b"PATCH\0\0\x01\0\x02AB\0\0\x05\0\0\0\x03ZEOF\0\0\x07";
        assert_eq!(apply_ips(b"01234", patch, 100).unwrap(), b"0AB34ZZ");
    }
    #[test]
    fn malformed_and_oversize_fail() {
        for p in [
            b"PATCH".as_slice(),
            b"PATCH\0\0\0\0\x02x",
            b"PATCH\xff\xff\xff\0\x01xEOF",
        ] {
            assert!(apply_ips(b"", p, 1024).is_err());
        }
    }
}
