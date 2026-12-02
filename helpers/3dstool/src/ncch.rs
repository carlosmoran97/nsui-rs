use crate::util::*;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn unit(h: &[u8]) -> Result<usize> {
    ensure!(
        h.len() >= 0x200 && &h[0x100..0x104] == b"NCCH",
        "Invalid NCCH header"
    );
    let n = 512usize
        .checked_shl(h[0x18e] as u32)
        .context("Invalid NCCH media unit")?;
    ensure!(n <= 1024 * 1024, "NCCH media unit too large");
    Ok(n)
}

/// Extract unencrypted CXI/CFA sections. Absent optional sections produce no output file.
pub fn extract_ncch(file: &Path, paths: &BTreeMap<String, PathBuf>) -> Result<()> {
    let data = read(file)?;
    let u = unit(&data)?;
    ensure!(data[0x18f] & 4 != 0, "Encrypted NCCH is not supported");
    let mut sections = vec![("header", 0, 0x200)];
    let exh = u32le(&data, 0x180)? as usize;
    ensure!(exh == 0 || exh == 0x400, "Unsupported NCCH exheader size");
    if exh > 0 {
        sections.push(("exh", 0x200, 0x800));
    }
    for (name, off, size) in [
        ("logo", 0x198, 0x19c),
        ("plain", 0x190, 0x194),
        ("exefs", 0x1a0, 0x1a4),
        ("romfs", 0x1b0, 0x1b4),
    ] {
        let start = (u32le(&data, off)? as usize)
            .checked_mul(u)
            .context("NCCH offset overflow")?;
        let len = (u32le(&data, size)? as usize)
            .checked_mul(u)
            .context("NCCH size overflow")?;
        if len > 0 {
            range(&data, start, len)?;
            sections.push((name, start, len));
        }
    }
    for (name, off, len) in sections {
        if let Some(path) = paths.get(name) {
            fs::write(path, range(&data, off, len)?)?;
        }
    }
    Ok(())
}

/// Rebuild an unencrypted CXI/CFA, recalculating section offsets and all NCCH hashes.
pub fn create_ncch(file: &Path, paths: &BTreeMap<String, PathBuf>) -> Result<()> {
    let header_path = paths
        .get("header")
        .context("NCCH creation requires --header")?;
    let template = read(header_path)?;
    let u = unit(&template)?;
    let block_align = u32le(&template, 0x104)? % 8 == 0
        && u32le(&template, 0x1b0)? % 8 == 0
        && u32le(&template, 0x1b4)? % 8 == 0;
    let mut out = template[..0x200].to_vec();
    out[0x18f] |= 4;
    let mut h = out.clone();
    if let Some(path) = paths.get("exh") {
        let bytes = read(path)?;
        ensure!(
            bytes.len() >= 0x800,
            "NCCH exheader must contain 0x800 bytes"
        );
        set32(&mut h, 0x180, 0x400)?;
        h[0x160..0x180].copy_from_slice(&hash(&bytes[..0x400]));
        out.extend_from_slice(&bytes[..0x800]);
    } else {
        set32(&mut h, 0x180, 0)?;
        h[0x160..0x180].fill(0);
    }
    let len = align(out.len(), u)?;
    resize(&mut out, len)?;
    for (name, offset_field, size_field, hash_field) in [
        ("logo", 0x198, 0x19c, Some(0x130)),
        ("plain", 0x190, 0x194, None),
        ("exefs", 0x1a0, 0x1a4, Some(0x1c0)),
        ("romfs", 0x1b0, 0x1b4, Some(0x1e0)),
    ] {
        if name == "romfs" {
            let len = align(out.len(), if block_align { 0x1000 } else { u })?;
            resize(&mut out, len)?;
        }
        if let Some(path) = paths.get(name) {
            let bytes = read(path)?;
            ensure!(!bytes.is_empty(), "Empty NCCH {name} section");
            let off = out.len();
            let size = align(bytes.len(), u)?;
            set32(&mut h, offset_field, off / u)?;
            set32(&mut h, size_field, size / u)?;
            let hash_size = match name {
                "logo" => size,
                "exefs" => {
                    ensure!(bytes.len() >= 0x200, "Truncated ExeFS");
                    let n = align(0x200, u)?;
                    set32(&mut h, 0x1a8, n / u)?;
                    n
                }
                "romfs" => {
                    ensure!(
                        bytes.get(..4) == Some(b"IVFC"),
                        "NCCH RomFS must be an unencrypted IVFC container"
                    );
                    let n = align(
                        align(0x60, 32)?
                            .checked_add(u32le(&bytes, 8)? as usize)
                            .context("IVFC size overflow")?,
                        u,
                    )?;
                    set32(&mut h, 0x1b8, n / u)?;
                    n
                }
                _ => 0,
            };
            if let Some(field) = hash_field {
                if hash_size <= bytes.len() {
                    h[field..field + 32].copy_from_slice(&hash(&bytes[..hash_size]));
                } else {
                    ensure!(name == "logo", "Truncated NCCH hash region");
                    let mut padded = bytes.clone();
                    resize(&mut padded, hash_size)?;
                    h[field..field + 32].copy_from_slice(&hash(&padded));
                }
            }
            let end = off.checked_add(size).context("NCCH size overflow")?;
            resize(&mut out, end)?;
            out[off..off + bytes.len()].copy_from_slice(&bytes);
        } else {
            set32(&mut h, offset_field, 0)?;
            set32(&mut h, size_field, 0)?;
            if let Some(field) = hash_field {
                h[field..field + 32].fill(0);
            }
            if name == "exefs" {
                set32(&mut h, 0x1a8, 0)?;
            }
            if name == "romfs" {
                set32(&mut h, 0x1b8, 0)?;
            }
        }
    }
    let len = align(out.len(), if block_align { 0x1000 } else { u })?;
    resize(&mut out, len)?;
    set32(&mut h, 0x104, out.len() / u)?;
    out[..0x200].copy_from_slice(&h);
    fs::write(file, out)?;
    Ok(())
}
