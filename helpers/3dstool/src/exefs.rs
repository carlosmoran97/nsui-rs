use crate::util::*;
use anyhow::{Context, Result, ensure};
use std::{collections::HashSet, fs, path::Path};

const HEADER: usize = 0x200;
const ENTRIES: usize = 10;
fn name(bytes: &[u8]) -> Result<String> {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let s = std::str::from_utf8(&bytes[..end]).context("Non-UTF-8 ExeFS name")?;
    safe_name(s)?;
    Ok(s.into())
}
fn filename(name: &str, index: usize) -> String {
    match name {
        "banner" => "banner.bnr".into(),
        "icon" => "icon.icn".into(),
        "logo" => "logo.darc.lz".into(),
        ".code" => "code.bin".into(),
        _ if index == 0 => "code.bin".into(),
        _ => format!("{name}.bin"),
    }
}

/// Extract a raw ExeFS; section hashes are checked before any section is written.
pub fn extract_exefs(
    file: &Path,
    dir: Option<&Path>,
    header: Option<&Path>,
    decompress: bool,
) -> Result<()> {
    let data = read(file)?;
    range(&data, 0, HEADER)?;
    let mut entries = Vec::new();
    let mut destinations = HashSet::new();
    let mut occupied = Vec::new();
    for i in 0..ENTRIES {
        let entry = &data[i * 16..i * 16 + 16];
        if entry[..8].iter().all(|b| *b == 0) {
            continue;
        }
        let n = name(&entry[..8])?;
        let off = u32le(entry, 8)? as usize;
        let len = u32le(entry, 12)? as usize;
        let bytes = range(&data, HEADER + off, len)?;
        let end = off.checked_add(len).context("ExeFS size overflow")?;
        ensure!(
            !occupied.iter().any(|(s, e)| off < *e && *s < end),
            "Overlapping ExeFS sections"
        );
        occupied.push((off, end));
        let expected = &data[HEADER - (i + 1) * 32..HEADER - i * 32];
        ensure!(expected == hash(bytes), "ExeFS {n} hash mismatch");
        let output = filename(&n, i);
        ensure!(
            destinations.insert(output.clone()),
            "Duplicate ExeFS output filename"
        );
        entries.push((i, output, bytes));
    }
    if let Some(dir) = dir {
        ensure_dir(dir)?;
        for (i, name, bytes) in entries {
            let bytes = if decompress && i == 0 {
                blz(bytes)?
            } else {
                bytes.to_vec()
            };
            fs::write(safe_child(dir, &name)?, bytes)?;
        }
    }
    if let Some(path) = header {
        fs::write(path, &data[..HEADER])?;
    }
    Ok(())
}
/// Rebuild an ExeFS from a section-name template, retaining raw `.code` bytes.
pub fn create_exefs(file: &Path, dir: &Path, header: &Path) -> Result<()> {
    let template = read(header)?;
    range(&template, 0, HEADER)?;
    let mut out = template[..HEADER].to_vec();
    out[..ENTRIES * 16].fill(0);
    out[0xc0..].fill(0);
    let mut next = 0;
    let mut names = HashSet::new();
    for i in 0..ENTRIES {
        let entry = &template[i * 16..i * 16 + 16];
        if entry[..8].iter().all(|b| *b == 0) {
            continue;
        }
        let n = name(&entry[..8])?;
        ensure!(names.insert(n.clone()), "Duplicate ExeFS section name");
        let path = safe_child(dir, &filename(&n, i))?;
        ensure!(
            path.exists(),
            "Missing ExeFS template section: {}",
            path.display()
        );
        ensure!(
            fs::symlink_metadata(&path)?.is_file(),
            "ExeFS input is not a regular file"
        );
        let bytes = read(&path)?;
        let off = out.len() - HEADER;
        out[next * 16..next * 16 + 8].copy_from_slice(&entry[..8]);
        set32(&mut out, next * 16 + 8, off)?;
        set32(&mut out, next * 16 + 12, bytes.len())?;
        out[HEADER - (next + 1) * 32..HEADER - next * 32].copy_from_slice(&hash(&bytes));
        ensure!(
            out.len()
                .checked_add(bytes.len())
                .is_some_and(|s| s <= MAX_FILE),
            "ExeFS exceeds output limit"
        );
        out.extend_from_slice(&bytes);
        let len = align(out.len(), 0x200)?;
        resize(&mut out, len)?;
        next += 1;
    }
    ensure!(
        next > 0,
        "ExeFS template contains no existing section files"
    );
    fs::write(file, out)?;
    Ok(())
}

fn blz(input: &[u8]) -> Result<Vec<u8>> {
    ensure!(input.len() >= 8, "Truncated BLZ footer");
    let footer = input.len() - 8;
    let flags = u32le(input, footer)? as usize;
    let top = flags & 0xffffff;
    let bottom = flags >> 24;
    let expanded = input
        .len()
        .checked_add(u32le(input, footer + 4)? as usize)
        .context("BLZ size overflow")?;
    ensure!(
        (8..=11).contains(&bottom) && top >= bottom && top <= input.len() && expanded <= MAX_FILE,
        "Invalid BLZ footer"
    );
    let end = input.len() - top;
    let mut src = input.len() - bottom;
    let mut dst = expanded;
    let mut out = input.to_vec();
    resize(&mut out, expanded)?;
    while src > end {
        src -= 1;
        let flag = out[src];
        for i in 0..8 {
            if flag & (0x80 >> i) == 0 {
                ensure!(src > end && dst > end, "Truncated BLZ literal");
                src -= 1;
                dst -= 1;
                out[dst] = out[src];
            } else {
                ensure!(src >= end + 2, "Truncated BLZ reference");
                src -= 1;
                let token = out[src];
                src -= 1;
                let offset = (((token as usize & 15) << 8) | out[src] as usize) + 3;
                let len = (token as usize >> 4) + 3;
                ensure!(
                    dst >= end + len && dst.checked_add(offset).is_some_and(|n| n <= out.len()),
                    "Invalid BLZ reference"
                );
                for _ in 0..len {
                    dst -= 1;
                    out[dst] = out[dst + offset];
                }
            }
            if src <= end {
                break;
            }
        }
    }
    ensure!(dst == end, "Incomplete BLZ output");
    Ok(out)
}
