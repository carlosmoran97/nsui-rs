//! Read the unencrypted CIA/NCCH structures used by NSUI, with bounds and hashes.
use anyhow::{Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};

fn le32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(o..o + 4)
            .ok_or_else(|| anyhow::anyhow!("Truncated container"))?
            .try_into()?,
    ))
}
fn be16(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(
        b.get(o..o + 2)
            .ok_or_else(|| anyhow::anyhow!("Truncated container"))?
            .try_into()?,
    ))
}
fn be32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(
        b.get(o..o + 4)
            .ok_or_else(|| anyhow::anyhow!("Truncated container"))?
            .try_into()?,
    ))
}
fn be64(b: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(
        b.get(o..o + 8)
            .ok_or_else(|| anyhow::anyhow!("Truncated container"))?
            .try_into()?,
    ))
}
fn align64(n: usize) -> Result<usize> {
    Ok(n.checked_add(63)
        .ok_or_else(|| anyhow::anyhow!("CIA size overflow"))?
        & !63)
}
pub fn first_content(cia: &[u8]) -> Result<&[u8]> {
    let info = parse(cia, false)?;
    cia.get(info.content_offset..info.content_offset + info.content_size)
        .ok_or_else(|| anyhow::anyhow!("Truncated CIA content"))
}
#[derive(Debug, Serialize)]
pub struct CiaInfo {
    pub title_id: String,
    pub version: [u16; 3],
    pub content_count: u16,
    pub content_offset: usize,
    pub content_size: usize,
    pub content_sha256: String,
    pub product_code: String,
    pub hashes_verified: bool,
}
pub fn parse(cia: &[u8], verify: bool) -> Result<CiaInfo> {
    let header = le32(cia, 0)? as usize;
    ensure!(
        header >= 0x2020 && header <= cia.len(),
        "Not a supported CIA header"
    );
    let cert_size = le32(cia, 8)? as usize;
    let ticket_size = le32(cia, 12)? as usize;
    let tmd_size = le32(cia, 16)? as usize;
    let cert = align64(header)?;
    let ticket = align64(
        cert.checked_add(cert_size)
            .ok_or_else(|| anyhow::anyhow!("CIA size overflow"))?,
    )?;
    let tmd_offset = align64(
        ticket
            .checked_add(ticket_size)
            .ok_or_else(|| anyhow::anyhow!("CIA size overflow"))?,
    )?;
    let content_offset = align64(
        tmd_offset
            .checked_add(tmd_size)
            .ok_or_else(|| anyhow::anyhow!("CIA size overflow"))?,
    )?;
    let tmd = cia
        .get(tmd_offset..tmd_offset + tmd_size)
        .ok_or_else(|| anyhow::anyhow!("Truncated TMD"))?;
    let sig = match be32(tmd, 0)? {
        0x10000 | 0x10003 => 0x240,
        0x10001 | 0x10004 => 0x140,
        0x10002 | 0x10005 => 0x80,
        _ => bail!("Unsupported TMD signature type"),
    };
    let title_id = be64(tmd, sig + 0x4c)?;
    let version = be16(tmd, sig + 0x9c)?;
    let count = be16(tmd, sig + 0x9e)?;
    ensure!(count > 0, "CIA has no content");
    let chunks = sig + 0x9c4;
    ensure!(
        tmd.len() >= chunks + count as usize * 0x30,
        "Truncated TMD chunk records"
    );
    let mut offset = content_offset;
    let mut first_size = 0;
    let mut first_hash = String::new();
    for i in 0..count as usize {
        let chunk = chunks + i * 0x30;
        let index = be16(tmd, chunk + 4)?;
        let enabled = cia
            .get(0x20 + index as usize / 8)
            .is_some_and(|b| b & (0x80 >> (index % 8)) != 0);
        ensure!(enabled, "Partial CIAs are unsupported");
        let content_type = be16(tmd, chunk + 6)?;
        ensure!(
            content_type & 1 == 0,
            "Encrypted CIA content is unsupported; provide a decrypted base"
        );
        let size: usize = be64(tmd, chunk + 8)?.try_into()?;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| anyhow::anyhow!("CIA content size overflow"))?;
        let data = cia
            .get(offset..end)
            .ok_or_else(|| anyhow::anyhow!("Truncated CIA content"))?;
        let hash = Sha256::digest(data);
        if verify {
            ensure!(
                hash.as_slice() == &tmd[chunk + 16..chunk + 48],
                "CIA content {index} SHA-256 mismatch"
            );
        }
        if i == 0 {
            first_size = size;
            first_hash = format!("{hash:x}");
        }
        offset = end;
    }
    let content = &cia[content_offset..content_offset + first_size];
    ensure!(
        content.get(0x100..0x104) == Some(b"NCCH"),
        "CIA does not contain an NCCH application"
    );
    if verify {
        let ncch_id = u64::from_le_bytes(content[0x118..0x120].try_into()?);
        ensure!(ncch_id == title_id, "TMD and NCCH title IDs disagree");
        verify_ncch(content)?;
    }
    Ok(CiaInfo {
        title_id: format!("{title_id:016X}"),
        version: [(version >> 10) & 63, (version >> 4) & 63, version & 15],
        content_count: count,
        content_offset,
        content_size: first_size,
        content_sha256: first_hash,
        product_code: String::from_utf8_lossy(&content[0x150..0x160])
            .trim_end_matches('\0')
            .into(),
        hashes_verified: verify,
    })
}
pub fn verify_ncch(c: &[u8]) -> Result<()> {
    ensure!(
        c.len() >= 0x200 && c.get(0x100..0x104) == Some(b"NCCH"),
        "Invalid NCCH"
    );
    ensure!(c[0x18f] & 4 != 0, "NCCH is encrypted");
    let unit = 0x200usize
        .checked_shl(c[0x18e] as u32)
        .ok_or_else(|| anyhow::anyhow!("Invalid NCCH unit size"))?;
    let exh_size = le32(c, 0x180)? as usize;
    if exh_size > 0 {
        let exh = c
            .get(0x200..0x200 + exh_size)
            .ok_or_else(|| anyhow::anyhow!("Truncated NCCH exheader"))?;
        ensure!(
            Sha256::digest(exh).as_slice() == &c[0x160..0x180],
            "NCCH exheader hash mismatch"
        );
    }
    for (name, off_field, size_field, hash_off) in [
        ("ExeFS", 0x1a0, 0x1a8, 0x1c0),
        ("RomFS", 0x1b0, 0x1b8, 0x1e0),
    ] {
        let off = (le32(c, off_field)? as usize)
            .checked_mul(unit)
            .ok_or_else(|| anyhow::anyhow!("NCCH offset overflow"))?;
        let size = (le32(c, size_field)? as usize)
            .checked_mul(unit)
            .ok_or_else(|| anyhow::anyhow!("NCCH size overflow"))?;
        if size > 0 {
            let data = c
                .get(
                    off..off
                        .checked_add(size)
                        .ok_or_else(|| anyhow::anyhow!("NCCH size overflow"))?,
                )
                .ok_or_else(|| anyhow::anyhow!("Truncated NCCH {name}"))?;
            ensure!(
                Sha256::digest(data).as_slice() == &c[hash_off..hash_off + 32],
                "NCCH {name} superblock hash mismatch"
            );
        }
    }
    Ok(())
}
