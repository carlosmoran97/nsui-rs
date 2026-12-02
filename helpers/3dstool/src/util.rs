use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const MAX_FILE: usize = 1024 * 1024 * 1024;
pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let size = fs::metadata(path)
        .with_context(|| format!("Read {}", path.display()))?
        .len();
    ensure!(
        size <= MAX_FILE as u64,
        "File exceeds the 1 GiB helper limit: {}",
        path.display()
    );
    fs::read(path).with_context(|| format!("Read {}", path.display()))
}
pub(crate) fn range(data: &[u8], off: usize, len: usize) -> Result<&[u8]> {
    data.get(
        off..off
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("Offset overflow"))?,
    )
    .ok_or_else(|| anyhow::anyhow!("Truncated structure at 0x{off:x}, size 0x{len:x}"))
}
pub(crate) fn u32le(data: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(range(data, off, 4)?.try_into()?))
}
pub(crate) fn u64le(data: &[u8], off: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(range(data, off, 8)?.try_into()?))
}
pub(crate) fn set32(data: &mut [u8], off: usize, value: usize) -> Result<()> {
    let v = u32::try_from(value).context("32-bit format size overflow")?;
    data.get_mut(off..off + 4)
        .context("Short structure")?
        .copy_from_slice(&v.to_le_bytes());
    Ok(())
}
pub(crate) fn set64(data: &mut [u8], off: usize, value: usize) -> Result<()> {
    data.get_mut(off..off + 8)
        .context("Short structure")?
        .copy_from_slice(&(value as u64).to_le_bytes());
    Ok(())
}
pub(crate) fn align(n: usize, a: usize) -> Result<usize> {
    ensure!(a.is_power_of_two(), "Invalid alignment");
    n.checked_add(a - 1)
        .map(|n| n & !(a - 1))
        .context("Alignment overflow")
}
pub(crate) fn resize(data: &mut Vec<u8>, len: usize) -> Result<()> {
    ensure!(len <= MAX_FILE, "Output exceeds 1 GiB helper limit");
    data.resize(len, 0);
    Ok(())
}
pub(crate) fn hash(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
pub(crate) fn safe_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']),
        "Unsafe filesystem entry name"
    );
    Ok(())
}
pub(crate) fn ensure_dir(path: &Path) -> Result<()> {
    if let Ok(m) = fs::symlink_metadata(path) {
        ensure!(
            !m.file_type().is_symlink() && m.is_dir(),
            "Extraction directory must not be a symlink or file: {}",
            path.display()
        );
    } else {
        fs::create_dir_all(path)?;
    }
    Ok(())
}
pub(crate) fn safe_child(parent: &Path, name: &str) -> Result<PathBuf> {
    safe_name(name)?;
    let p = parent.join(name);
    if let Ok(m) = fs::symlink_metadata(&p) {
        ensure!(
            !m.file_type().is_symlink(),
            "Refusing symbolic link: {}",
            p.display()
        );
    }
    Ok(p)
}
pub(crate) fn utf16(bytes: &[u8]) -> Result<String> {
    ensure!(bytes.len().is_multiple_of(2), "Odd UTF-16 name size");
    String::from_utf16(
        &bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )
    .context("Invalid UTF-16 filename")
}
