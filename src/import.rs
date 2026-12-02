//! Read embedded NSUI data directly from PE/.NET resource tables. No managed code
//! is loaded, executed, or deserialized, and no network access is involved.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Debug, Serialize)]
pub struct ResourceEntry {
    pub name: String,
    pub file: String,
    pub size: usize,
    pub sha256: String,
}

fn slice(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    data.get(
        offset
            ..offset
                .checked_add(size)
                .context("Resource offset overflow")?,
    )
    .context("Truncated PE or managed resource data")
}
fn u16le(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(slice(data, offset, 2)?.try_into()?))
}
fn u32le(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(slice(data, offset, 4)?.try_into()?))
}
fn seven_bit(data: &[u8], cursor: &mut usize) -> Result<usize> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = *data
            .get(*cursor)
            .context("Truncated managed resource string length")?;
        *cursor += 1;
        ensure!(shift < 28 || byte < 16, "Managed resource length overflow");
        value |= u32::from(byte & 127) << shift;
        if byte & 128 == 0 {
            return Ok(value as usize);
        }
    }
    bail!("Invalid managed resource length")
}
fn string_utf8(data: &[u8], cursor: &mut usize) -> Result<String> {
    let size = seven_bit(data, cursor)?;
    let text = std::str::from_utf8(slice(data, *cursor, size)?)?.to_owned();
    *cursor += size;
    Ok(text)
}
fn align(value: usize, boundary: usize) -> Result<usize> {
    Ok(value
        .checked_add(boundary - 1)
        .context("Resource alignment overflow")?
        & !(boundary - 1))
}

fn managed_resources(pe: &[u8]) -> Result<&[u8]> {
    ensure!(
        pe.starts_with(b"MZ"),
        "Expected the original NSUI Windows EXE (PE/.NET assembly)"
    );
    let pe_offset = u32le(pe, 0x3c)? as usize;
    ensure!(
        slice(pe, pe_offset, 4)? == b"PE\0\0",
        "Invalid PE signature"
    );
    let count = u16le(pe, pe_offset + 6)? as usize;
    let optional_size = u16le(pe, pe_offset + 20)? as usize;
    let optional = pe_offset + 24;
    let directory = match u16le(pe, optional)? {
        0x10b => optional + 96,
        0x20b => optional + 112,
        _ => bail!("Unsupported PE optional header"),
    };
    let cli_rva = u32le(pe, directory + 14 * 8)?;
    let section_offset = optional
        .checked_add(optional_size)
        .context("PE section overflow")?;
    let rva_offset = |rva: u32, length: usize| -> Result<usize> {
        for index in 0..count {
            let section = section_offset + index * 40;
            let virtual_size = u32le(pe, section + 8)?;
            let address = u32le(pe, section + 12)?;
            let raw_size = u32le(pe, section + 16)?;
            let raw_offset = u32le(pe, section + 20)?;
            if rva >= address && (rva - address) < virtual_size.max(raw_size) {
                let relative = (rva - address) as usize;
                ensure!(
                    relative
                        .checked_add(length)
                        .is_some_and(|end| end <= raw_size as usize),
                    "Managed resource extends outside its PE section"
                );
                let offset = (raw_offset as usize)
                    .checked_add(relative)
                    .context("PE address overflow")?;
                slice(pe, offset, length)?;
                return Ok(offset);
            }
        }
        bail!("Managed resource address is absent from the PE sections")
    };
    ensure!(cli_rva != 0, "PE file is not a .NET assembly");
    let cli = rva_offset(cli_rva, 40)?;
    let resource_rva = u32le(pe, cli + 24)?;
    let resource_size = u32le(pe, cli + 28)? as usize;
    ensure!(
        resource_rva != 0 && resource_size > 0,
        "Assembly has no embedded managed resources"
    );
    let offset = rva_offset(resource_rva, resource_size)?;
    slice(pe, offset, resource_size)
}

struct RawResource<'a> {
    name: String,
    bytes: &'a [u8],
}
fn resource_table(data: &[u8]) -> Result<Vec<RawResource<'_>>> {
    ensure!(
        u32le(data, 0)? == 0xbeefcace,
        "Invalid .NET .resources signature"
    );
    ensure!(
        u32le(data, 4)? == 1,
        "Unsupported .resources header version"
    );
    let header_size = u32le(data, 8)? as usize;
    let version_pos = 12usize
        .checked_add(header_size)
        .context("Resource header overflow")?;
    ensure!(
        u32le(data, version_pos)? == 2,
        "Only .NET resource format version 2 is supported"
    );
    let count = u32le(data, version_pos + 4)? as usize;
    let type_count = u32le(data, version_pos + 8)? as usize;
    ensure!(
        count <= 100_000 && type_count <= 100_000,
        "Resource table is unreasonably large"
    );
    let mut cursor = version_pos + 12;
    for _ in 0..type_count {
        string_utf8(data, &mut cursor)?;
    }
    cursor = align(cursor, 8)?;
    let positions = cursor
        .checked_add(count * 4)
        .context("Resource name table overflow")?;
    let data_pointer = positions
        .checked_add(count * 4)
        .context("Resource name table overflow")?;
    let data_start = u32le(data, data_pointer)? as usize;
    ensure!(
        data_start <= data.len(),
        "Resource data table is outside the resource stream"
    );
    let names_start = data_pointer + 4;
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let position = u32le(data, positions + index * 4)? as usize;
        let mut name_pos = names_start
            .checked_add(position)
            .context("Resource name offset overflow")?;
        let size = seven_bit(data, &mut name_pos)?;
        ensure!(
            size % 2 == 0 && size <= 65536,
            "Invalid UTF-16 resource name"
        );
        let bytes = slice(data, name_pos, size)?;
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let name = String::from_utf16(&units)?;
        let relative = u32le(data, name_pos + size)? as usize;
        let offset = data_start
            .checked_add(relative)
            .context("Resource data offset overflow")?;
        ensure!(
            offset < data.len(),
            "Resource data offset is outside the resource stream"
        );
        entries.push((name, offset));
    }
    let mut offsets: Vec<usize> = entries.iter().map(|e| e.1).collect();
    offsets.sort_unstable();
    offsets.dedup();
    offsets.push(data.len());
    entries
        .into_iter()
        .map(|(name, start)| {
            let end = offsets[offsets.binary_search(&start).expect("Entry offset exists") + 1];
            Ok(RawResource {
                name,
                bytes: slice(data, start, end - start)?,
            })
        })
        .collect()
}
fn png_payload(bytes: &[u8]) -> Option<&[u8]> {
    let signature = b"\x89PNG\r\n\x1a\n";
    let start = bytes.windows(8).position(|b| b == signature)?;
    let mut cursor = start + 8;
    loop {
        let header = bytes.get(cursor..cursor.checked_add(8)?)?;
        let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = cursor.checked_add(size)?.checked_add(12)?;
        bytes.get(cursor..end)?;
        if &header[4..8] == b"IEND" && size == 0 {
            return bytes.get(start..end);
        }
        cursor = end;
    }
}

/// Extract the same non-executable data as scripts/extract_resources.py directly
/// from a local NSUI EXE. Serialized .NET values are never instantiated.
pub fn import(executable: &Path, output: &Path) -> Result<Vec<ResourceEntry>> {
    let size = fs::metadata(executable)?.len();
    ensure!(
        (64..=1024 * 1024 * 1024).contains(&size),
        "NSUI EXE must be between 64 bytes and 1 GiB"
    );
    let bytes = fs::read(executable).context("Read local NSUI assembly")?;
    let resources = managed_resources(&bytes)?;
    let mut cursor = 0usize;
    let mut selected = None;
    while cursor
        .checked_add(4)
        .is_some_and(|end| end <= resources.len())
    {
        let size = u32le(resources, cursor)? as usize;
        let block = slice(resources, cursor + 4, size)?;
        if block.starts_with(&0xbeefcaceu32.to_le_bytes()) {
            let table = resource_table(block)?;
            if table.iter().any(|e| e.name == "icon_bin_template")
                && table.iter().any(|e| e.name == "base_cia_gba_vc")
            {
                ensure!(
                    selected.is_none(),
                    "Assembly has multiple ambiguous NSUI resource tables"
                );
                selected = Some(table);
            }
        }
        cursor = align(
            cursor
                .checked_add(4)
                .and_then(|p| p.checked_add(size))
                .context("Resource stream overflow")?,
            8,
        )?;
    }
    let table = selected.context("NSUI data resources were not found in this assembly")?;
    fs::create_dir_all(output)?;
    let mut written = BTreeSet::new();
    let mut manifest = Vec::new();
    for entry in table {
        let name = entry.name;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || name.starts_with("tool_")
            || name.starts_with("dll_")
            || name == "bgb"
        {
            continue;
        }
        let mut position = 0;
        let code = seven_bit(entry.bytes, &mut position)?;
        let (extension, payload): (&str, Vec<u8>) = match code {
            1 => ("txt", string_utf8(entry.bytes, &mut position)?.into_bytes()),
            32 | 33 => {
                let size = u32le(entry.bytes, position)? as usize;
                let payload = slice(entry.bytes, position + 4, size)?.to_vec();
                (
                    if name.starts_with("base_cia_") {
                        "cia"
                    } else {
                        "bin"
                    },
                    payload,
                )
            }
            64.. => {
                let Some(png) = png_payload(&entry.bytes[position..]) else {
                    continue;
                };
                ("png", png.to_vec())
            }
            _ => continue,
        };
        let file = format!("{name}.{extension}");
        ensure!(
            written.insert(file.clone()),
            "Duplicate resource filename: {file}"
        );
        let mut staged = tempfile::NamedTempFile::new_in(output)?;
        std::io::Write::write_all(&mut staged, &payload)?;
        staged.persist(output.join(&file)).map_err(|e| e.error)?;
        manifest.push(ResourceEntry {
            name,
            file,
            size: payload.len(),
            sha256: format!("{:x}", Sha256::digest(&payload)),
        });
    }
    ensure!(
        manifest.iter().any(|e| e.name == "icon_bin_template")
            && manifest.iter().any(|e| e.name == "base_cia_gba_vc"),
        "NSUI resource import is incomplete"
    );
    manifest.sort_by(|a, b| a.name.cmp(&b.name));
    let mut staged = tempfile::NamedTempFile::new_in(output)?;
    serde_json::to_writer_pretty(&mut staged, &manifest)?;
    staged
        .persist(output.join("manifest.json"))
        .map_err(|e| e.error)?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_pe_and_truncated_tables() {
        for length in 0..1024 {
            let bytes = vec![0xff; length];
            assert!(managed_resources(&bytes).is_err());
            assert!(resource_table(&bytes).is_err());
        }
    }
    #[test]
    fn png_scanner_requires_real_chunk_boundaries() {
        assert!(png_payload(b"junk\x89PNG\r\n\x1a\nIEND\xaeB`\x82").is_none());
        let png = b"junk\x89PNG\r\n\x1a\n\0\0\0\0IEND\xaeB`\x82suffix";
        assert_eq!(png_payload(png).unwrap(), &png[4..24]);
    }
}
