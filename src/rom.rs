use crate::catalog;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub const MAX_ROM_SIZE: u64 = 512 * 1024 * 1024;
#[derive(Debug, Clone, Serialize)]
pub struct RomInfo {
    pub platform: String,
    pub title: String,
    pub size: usize,
    pub crc32: u32,
    pub sha256: String,
    pub game_code: Option<String>,
    pub mapper: Option<u16>,
    pub save_type: Option<String>,
    pub warnings: Vec<String>,
}
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let size = fs::metadata(path)
        .with_context(|| format!("Read {}", path.display()))?
        .len();
    ensure!(
        size > 0 && size <= MAX_ROM_SIZE,
        "ROM must be between 1 byte and 512 MiB"
    );
    Ok(fs::read(path)?)
}
pub fn inspect(path: &Path, override_platform: Option<&str>) -> Result<RomInfo> {
    let data = read(path)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let id = if let Some(id) = override_platform {
        catalog::platform(id)?.id
    } else if data.starts_with(b"NES\x1a") || data.starts_with(b"TNES") {
        "nes"
    } else if data.starts_with(b"FDS\x1a") {
        "fds"
    } else if data.starts_with(b"LYNX") {
        "lnx"
    } else if ext == "bin" && data.get(0x100..0x104) == Some(b"SEGA") {
        "gen"
    } else if let Some(p) = catalog::PLATFORMS
        .iter()
        .find(|p| p.extensions.contains(&ext.as_str()))
    {
        p.id
    } else {
        bail!("Cannot identify this ROM. Choose a platform explicitly (required for .bin files).");
    };
    let mut info = RomInfo {
        platform: id.into(),
        title: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        size: data.len(),
        crc32: crc32fast::hash(&data),
        sha256: format!("{:x}", Sha256::digest(&data)),
        game_code: None,
        mapper: None,
        save_type: None,
        warnings: vec![],
    };
    match id {
        "gba" => {
            ensure!(
                data.len() >= 0xc0 && data.len() <= 32 * 1024 * 1024,
                "GBA ROM must be 192 bytes–32 MiB"
            );
            info.game_code = Some(ascii(&data[0xac..0xb0]));
            if data[0xb2] != 0x96 {
                info.warnings
                    .push("GBA fixed header byte is not 0x96; this may not be a valid ROM.".into());
            }
            let check = data[0xa0..=0xbc]
                .iter()
                .fold(0u8, |n, b| n.wrapping_sub(*b))
                .wrapping_sub(0x19);
            if check != data[0xbd] {
                info.warnings
                    .push("GBA header checksum does not match.".into());
            }
            info.save_type = Some(gba_save_name(&data).into());
            if contains(&data, b"EEPROM_V") {
                info.warnings.push("EEPROM size cannot be established from the signature alone. Select the correct 512 B or 8 KiB save type before using GBA VC.".into());
            }
        }
        "gb" | "gbc" => {
            ensure!(
                data.len() >= 0x150,
                "Game Boy ROM is shorter than its header"
            );
            if data[0x143] & 0x80 != 0 && override_platform.is_none() {
                info.platform = "gbc".into();
            }
            let check = data[0x134..=0x14c]
                .iter()
                .fold(0u8, |n, b| n.wrapping_sub(*b).wrapping_sub(1));
            if check != data[0x14d] {
                info.warnings
                    .push("Game Boy header checksum does not match.".into());
            }
            info.save_type = Some(format!("Cartridge type 0x{:02X}", data[0x147]));
        }
        "nes" => {
            ensure!(
                data.len() >= 16 && (data.starts_with(b"NES\x1a") || data.starts_with(b"TNES")),
                "Expected iNES, NES 2.0, or TNES header"
            );
            if data.starts_with(b"NES\x1a") {
                let nes2 = data[7] & 0x0c == 8;
                info.mapper = Some(
                    (data[6] as u16 >> 4)
                        | (data[7] as u16 & 0xf0)
                        | if nes2 { (data[8] as u16 & 15) << 8 } else { 0 },
                );
                if data[6] & 4 != 0 {
                    info.warnings
                        .push("ROM has a trainer. Use a RetroArch engine.".into());
                }
                let min = 16
                    + usize::from(data[6] & 4 != 0) * 512
                    + data[4] as usize * 16384
                    + data[5] as usize * 8192;
                if !nes2 {
                    ensure!(
                        data.len() >= min,
                        "iNES header declares more ROM data than the file contains"
                    );
                }
            }
        }
        "snes" => {
            ensure!(data.len() >= 32768, "SNES ROM is smaller than 32 KiB");
        }
        "psx" => {
            info.warnings.push("PlayStation performance depends on the game and 3DS model; New 3DS is recommended.".into());
        }
        _ => {}
    }
    Ok(info)
}
fn ascii(data: &[u8]) -> String {
    String::from_utf8_lossy(data)
        .trim_matches(['\0', ' '])
        .to_string()
}
pub fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|w| w == needle)
}
pub fn gba_save_name(data: &[u8]) -> &'static str {
    if contains(data, b"FLASH1M_V") {
        "Flash 128 KiB"
    } else if contains(data, b"FLASH512_V") || contains(data, b"FLASH_V") {
        "Flash 64 KiB"
    } else if contains(data, b"SRAM_V") || contains(data, b"SRAM_F_V") {
        "SRAM / FRAM 32 KiB"
    } else if contains(data, b"EEPROM_V") {
        "EEPROM (size requires selection)"
    } else {
        "No save signature found"
    }
}
pub fn gba_save_flag(data: &[u8]) -> Result<u8> {
    let rtc = contains(data, b"SIIRTC_V");
    if contains(data, b"FLASH1M_V") {
        Ok(if rtc { 10 } else { 11 })
    } else if contains(data, b"FLASH512_V") || contains(data, b"FLASH_V") {
        Ok(if rtc { 8 } else { 9 })
    } else if contains(data, b"SRAM_V") || contains(data, b"SRAM_F_V") {
        Ok(14)
    } else if contains(data, b"EEPROM_V") {
        bail!(
            "Select a GBA EEPROM save type explicitly: the ROM signature does not reveal its size"
        )
    } else {
        Ok(15)
    }
}

/// Port of NSUI's iNES → TNES header conversion. Keep the original 16-byte layout.
pub fn nes_vc(data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() >= 16, "Truncated NES ROM");
    if data.starts_with(b"TNES") {
        return Ok(data.to_vec());
    }
    ensure!(
        data.starts_with(b"NES\x1a") && data[7] & 0x0c != 8,
        "NES VC requires iNES 1.0; choose FCEUmm for NES 2.0"
    );
    ensure!(
        data[6] & 4 == 0,
        "NES VC does not support trainers; choose FCEUmm"
    );
    let mapper = (data[6] >> 4) | (data[7] & 0xf0);
    let mapper = match mapper {
        0 => 0,
        1 => 1,
        2 | 71 => 6,
        3 => 7,
        4 => 3,
        5 => 5,
        7 => 9,
        9 => 2,
        10 => 4,
        n => bail!("Mapper {n} is unsupported by NES VC; choose FCEUmm or Nestopia"),
    };
    let mut out = data.to_vec();
    out[..4].copy_from_slice(b"TNES");
    out[4] = mapper;
    out[5] = data[4]
        .checked_mul(2)
        .context("PRG is too large for NES VC")?;
    out[6] = data[5];
    out[7] = u8::from(data[6] & 2 != 0);
    out[8] = if data[6] & 8 != 0 {
        0
    } else if data[6] & 1 != 0 {
        2
    } else {
        1
    };
    out[9] = u8::from(data[5] == 0);
    Ok(out)
}
