use crate::{catalog, rom};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Project {
    pub format_version: u32,
    pub platform: String,
    pub engine: String,
    pub rom: PathBuf,
    pub short_title: String,
    pub long_title: String,
    pub publisher: String,
    pub unique_id: String,
    pub product_code: String,
    pub version: [u8; 3],
    pub icon: Option<PathBuf>,
    pub banner_image: Option<PathBuf>,
    pub banner_audio: Option<PathBuf>,
    pub banner_binary: Option<PathBuf>,
    pub bios: Option<PathBuf>,
    pub bottom_image: Option<PathBuf>,
    pub patches: Vec<PathBuf>,
    pub gba_save_type: Option<u8>,
    pub gba_ghosting: u8,
    pub gba_original_colors: bool,
    pub smooth: bool,
    pub rewind: bool,
    pub auto_save: bool,
    pub show_activity: bool,
    pub screen_size: [u32; 2],
    pub core_options: BTreeMap<String, String>,
    pub button_map: BTreeMap<String, u8>,
}
impl Default for Project {
    fn default() -> Self {
        Self {
            format_version: 1,
            platform: "gba".into(),
            engine: "vc".into(),
            rom: PathBuf::new(),
            short_title: String::new(),
            long_title: String::new(),
            publisher: "Homebrew".into(),
            unique_id: "F0000".into(),
            product_code: "NSUI".into(),
            version: [1, 0, 0],
            icon: None,
            banner_image: None,
            banner_audio: None,
            banner_binary: None,
            bios: None,
            bottom_image: None,
            patches: vec![],
            gba_save_type: None,
            gba_ghosting: 0,
            gba_original_colors: true,
            smooth: false,
            rewind: false,
            auto_save: false,
            show_activity: true,
            screen_size: [360, 240],
            core_options: BTreeMap::new(),
            button_map: BTreeMap::new(),
        }
    }
}
impl Project {
    pub fn from_rom(path: &Path, platform_override: Option<&str>) -> Result<Self> {
        let info = rom::inspect(path, platform_override)?;
        let plat = catalog::platform(&info.platform)?;
        Ok(Self {
            rom: fs::canonicalize(path)?,
            platform: info.platform.clone(),
            engine: plat.engines[0].id.into(),
            short_title: info.title.chars().take(63).collect(),
            long_title: info.title.clone(),
            unique_id: format!("{:05X}", 0xf0000 | (info.crc32 & 0xffff)),
            product_code: format!("{:04X}", info.crc32 & 0xffff),
            screen_size: if info.platform == "gba" {
                [360, 240]
            } else {
                [320, 240]
            },
            ..Self::default()
        })
    }
    pub fn title_id(&self) -> Result<u64> {
        ensure!(
            self.unique_id.len() == 5 && self.unique_id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Unique ID must be exactly five hexadecimal digits"
        );
        let id = u32::from_str_radix(&self.unique_id, 16)?;
        ensure!(
            (0x300..=0xfffff).contains(&id),
            "Unique ID must be between 00300 and FFFFF"
        );
        Ok(0x0004_0000_0000_0000 | ((id as u64) << 8))
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.format_version == 1, "Unsupported project version");
        let plat = catalog::platform(&self.platform)?;
        let engine = plat.engine(&self.engine)?;
        self.title_id()?;
        for (label, text, max) in [
            ("Short title", &self.short_title, 63),
            ("Long title", &self.long_title, 127),
            ("Publisher", &self.publisher, 63),
        ] {
            ensure!(
                !text.trim().is_empty()
                    && text.encode_utf16().count() <= max
                    && !text.contains('\0'),
                "{label} must have 1–{max} UTF-16 units and no NUL characters"
            );
        }
        ensure!(
            self.product_code.len() == 4
                && self
                    .product_code
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
            "Product code must be four uppercase letters or digits"
        );
        ensure!(
            self.version[0] <= 63 && self.version[1] <= 63 && self.version[2] <= 15,
            "Version must be major 0–63, minor 0–63, micro 0–15"
        );
        ensure!(self.rom.is_file(), "Select an existing ROM file");
        for path in self.patches.iter().chain(
            [
                &self.icon,
                &self.banner_image,
                &self.banner_audio,
                &self.banner_binary,
                &self.bios,
                &self.bottom_image,
            ]
            .into_iter()
            .filter_map(|x| x.as_ref()),
        ) {
            ensure!(path.is_file(), "Missing input: {}", path.display());
        }
        if let Some(bios) = engine.bios {
            ensure!(
                self.bios.is_some(),
                "{} requires a BIOS file ({bios})",
                engine.name
            );
        }
        ensure!(
            self.gba_save_type.is_none_or(|n| n <= 15),
            "GBA save type must be 0–15"
        );
        ensure!(
            self.screen_size[0] > 0
                && self.screen_size[0] <= 400
                && self.screen_size[1] > 0
                && self.screen_size[1] <= 240,
            "Screen size must fit in 400 × 240"
        );
        for (key, value) in &self.core_options {
            ensure!(
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "Invalid core option key"
            );
            ensure!(
                !value.contains(['\n', '\r', '"', '\0']),
                "Core option values cannot contain quotes or control characters"
            );
        }
        for (button, index) in &self.button_map {
            ensure!(
                [
                    "a", "b", "x", "y", "l", "r", "l2", "r2", "l3", "r3", "start", "select", "up",
                    "down", "left", "right"
                ]
                .contains(&button.as_str())
                    && *index <= 31,
                "Invalid button mapping"
            );
        }
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let mut p: Self =
            serde_json::from_slice(&fs::read(path)?).context("Read NSUI Rust JSON project")?;
        ensure!(p.format_version == 1, "Unsupported project version");
        catalog::platform(&p.platform)?.engine(&p.engine)?;
        let parent = fs::canonicalize(path)?.parent().unwrap().to_path_buf();
        let resolve = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = parent.join(&*p);
            }
        };
        resolve(&mut p.rom);
        for path in &mut p.patches {
            resolve(path);
        }
        for path in [
            &mut p.icon,
            &mut p.banner_image,
            &mut p.banner_audio,
            &mut p.banner_binary,
            &mut p.bios,
            &mut p.bottom_image,
        ]
        .into_iter()
        .flatten()
        {
            resolve(path);
        }
        Ok(p)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        if path.exists() {
            let destination = fs::canonicalize(path)?;
            for input in std::iter::once(&self.rom).chain(self.patches.iter()).chain(
                [
                    &self.icon,
                    &self.banner_image,
                    &self.banner_audio,
                    &self.banner_binary,
                    &self.bios,
                    &self.bottom_image,
                ]
                .into_iter()
                .filter_map(|p| p.as_ref()),
            ) {
                ensure!(
                    fs::canonicalize(input).ok().as_ref() != Some(&destination),
                    "Project file cannot replace an input file"
                );
            }
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}
