//! Pure Rust replacement for bannertool's HOME Menu asset writers.
//!
//! Translated from the MIT-licensed Steveice10/Epicpkmn11 bannertool sources.
//! No C/FFI code or helper executable is used by this library or its CLI.
#![forbid(unsafe_code)]

pub mod audio;
pub mod lz11;
mod template;
mod vorbis;
mod vorbis_db;

use anyhow::{Context, Result, bail, ensure};
use audio::{put16, put32};
use image::RgbaImage;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const VERSION: &str = "bannertool-rs 0.1.0";
pub const HELP: &str = "bannertool-rs — pure Rust HOME Menu asset writer\n\
Commands:\n\
  makebanner -i image.png [-a sound.wav | -ca sound.cwav] -o banner.bnr\n\
  makesmdh -i icon.png -s title -l description -p publisher -o icon.icn\n\
  makecwav -i sound.wav -o sound.cwav [-l true -s start -e end]\n\
  lz11 -i input -o compressed\n\
  unlz11 -i compressed -o output\n\
makebanner accepts all 14 regional image/CGFX selectors from upstream.\n\
WAV supports integer PCM 8/16/24/32-bit and float 32/64-bit; Ogg/Vorbis supports mono/stereo floor 1.\n";

const IMAGE_OPTIONS: [(&str, &str); 14] = [
    ("i", "image"),
    ("eei", "eurenglishimage"),
    ("efi", "eurfrenchimage"),
    ("egi", "eurgermanimage"),
    ("eii", "euritalianimage"),
    ("esi", "eurspanishimage"),
    ("edi", "eurdutchimage"),
    ("epi", "eurportugueseimage"),
    ("eri", "eurrussianimage"),
    ("jji", "jpnjapaneseimage"),
    ("uei", "usaenglishimage"),
    ("ufi", "usafrenchimage"),
    ("usi", "usaspanishimage"),
    ("upi", "usaportugueseimage"),
];
const CGFX_OPTIONS: [(&str, &str); 14] = [
    ("ci", "cgfximage"),
    ("eeci", "eurenglishcgfximage"),
    ("efci", "eurfrenchcgfximage"),
    ("egci", "eurgermancgfximage"),
    ("eici", "euritaliancgfximage"),
    ("esci", "eurspanishcgfximage"),
    ("edci", "eurdutchcgfximage"),
    ("epci", "eurportuguesecgfximage"),
    ("erci", "eurrussiancgfximage"),
    ("jjci", "jpnjapanesecgfximage"),
    ("ueci", "usaenglishcgfximage"),
    ("ufci", "usafrenchcgfximage"),
    ("usci", "usaspanishcgfximage"),
    ("upci", "usaportuguesecgfximage"),
];

/// Execute a compatible CLI operation relative to `working_dir`, without changing
/// process-global working directory (safe for concurrent GUI worker threads).
pub fn run(args: &[String], working_dir: &Path) -> Result<String> {
    if args.is_empty()
        || args
            .iter()
            .any(|s| matches!(s.as_str(), "--help" | "-h" | "-help"))
    {
        return Ok(HELP.into());
    }
    if args[0] == "--version" || args[0] == "-v" {
        return Ok(format!("{VERSION}\n"));
    }
    let command = &args[0];
    let mut opts = Options::parse(&args[1..])?;
    match command.as_str() {
        "makebanner" => {
            let output = opts.required("o", "output")?;
            let audio = opts.take("a", "audio");
            let existing = opts.take("ca", "cwavaudio");
            ensure!(
                audio.is_some() || existing.is_some(),
                "makebanner requires -a WAV or -ca CWAV"
            );
            let mut cgfxs: [Option<Vec<u8>>; 14] = std::array::from_fn(|_| None);
            for i in 0..14 {
                let image = opts.take(IMAGE_OPTIONS[i].0, IMAGE_OPTIONS[i].1);
                let cgfx = opts.take(CGFX_OPTIONS[i].0, CGFX_OPTIONS[i].1);
                cgfxs[i] = if let Some(path) = cgfx {
                    let bytes = read(&resolve(working_dir, &path), 0xff_ffff)?;
                    ensure!(
                        bytes.starts_with(b"CGFX"),
                        "CGFX input must begin with CGFX"
                    );
                    Some(bytes)
                } else if let Some(path) = image {
                    Some(cgfx_from_image(&load_image(
                        &resolve(working_dir, &path),
                        256,
                        128,
                    )?)?)
                } else {
                    None
                };
            }
            opts.finish()?;
            let sound = if let Some(path) = existing {
                let bytes = read(&resolve(working_dir, &path), 64 * 1024 * 1024)?;
                audio::validate_cwav(&bytes)?;
                bytes
            } else {
                audio::cwav(
                    &audio::decode(&read(
                        &resolve(working_dir, &audio.unwrap()),
                        64 * 1024 * 1024,
                    )?)?,
                    false,
                    0,
                    0,
                )?
            };
            fs::write(resolve(working_dir, &output), banner(&cgfxs, &sound)?)?;
            Ok(format!("Created banner \"{output}\".\n"))
        }
        "makecwav" => {
            let input = opts.required("i", "input")?;
            let output = opts.required("o", "output")?;
            let looping = match opts
                .take("l", "loop")
                .unwrap_or_else(|| "false".into())
                .to_ascii_lowercase()
                .as_str()
            {
                "true" => true,
                "false" => false,
                _ => bail!("Loop must be true or false"),
            };
            let start = opts.number("s", "loopstartframe", 0)?;
            let end = opts.number("e", "loopendframe", 0)?;
            opts.finish()?;
            let pcm = audio::decode(&read(&resolve(working_dir, &input), 64 * 1024 * 1024)?)?;
            fs::write(
                resolve(working_dir, &output),
                audio::cwav(&pcm, looping, start, end)?,
            )?;
            Ok(format!("Created CWAV \"{output}\".\n"))
        }
        "makesmdh" => make_smdh(opts, working_dir),
        "lz11" | "unlz11" => {
            let input = opts.required("i", "input")?;
            let output = opts.required("o", "output")?;
            opts.finish()?;
            let bytes = read(&resolve(working_dir, &input), 32 * 1024 * 1024)?;
            let bytes = if command == "lz11" {
                lz11::compress(&bytes)?
            } else {
                lz11::decompress(&bytes)?
            };
            fs::write(resolve(working_dir, &output), bytes)?;
            Ok(format!("Wrote \"{output}\".\n"))
        }
        _ => bail!("Unknown bannertool command: {command}"),
    }
}

pub fn cgfx_from_image(image: &RgbaImage) -> Result<Vec<u8>> {
    ensure!(
        image.dimensions() == (256, 128),
        "Banner image must be exactly 256 × 128 pixels"
    );
    let mut cgfx = template::CGFX_HEADER.to_vec();
    cgfx.extend_from_slice(&tiled(image, false));
    Ok(cgfx)
}
pub fn banner(cgfxs: &[Option<Vec<u8>>; 14], cwav: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        cgfxs.iter().any(Option::is_some),
        "A banner needs at least one image/CGFX"
    );
    audio::validate_cwav(cwav)?;
    let mut out = vec![0; 0x88];
    out[..4].copy_from_slice(b"CBMD");
    for (i, cgfx) in cgfxs.iter().enumerate() {
        if let Some(cgfx) = cgfx {
            ensure!(cgfx.starts_with(b"CGFX"), "Invalid CGFX in slot {i}");
            let offset = out.len();
            put32(&mut out, 8 + i * 4, offset as u32);
            out.extend_from_slice(&lz11::compress(cgfx)?);
        }
    }
    out.resize((out.len() + 15) & !15, 0);
    let offset = out.len();
    put32(&mut out, 0x84, offset as u32);
    out.extend_from_slice(cwav);
    Ok(out)
}
fn load_image(path: &Path, width: u32, height: u32) -> Result<RgbaImage> {
    let mut reader = image::ImageReader::open(path)
        .with_context(|| format!("Open image {}", path.display()))?
        .with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?.to_rgba8();
    ensure!(
        image.dimensions() == (width, height),
        "Image must be exactly {width} × {height} pixels"
    );
    Ok(image)
}
fn tiled(image: &RgbaImage, rgb565: bool) -> Vec<u8> {
    let (w, h) = image.dimensions();
    let mut out = vec![0; (w * h * 2) as usize];
    for y in 0..h {
        for x in 0..w {
            let p = image.get_pixel(x, y).0;
            let color = if rgb565 {
                let alpha = p[3] as f32 / 255.;
                let r = (p[0] as f32 * alpha) as u8;
                let g = (p[1] as f32 * alpha) as u8;
                let b = (p[2] as f32 * alpha) as u8;
                (u16::from(r & 0xf8) << 8) | (u16::from(g & 0xfc) << 3) | u16::from(b >> 3)
            } else {
                (u16::from(p[0] & 0xf0) << 8)
                    | (u16::from(p[1] & 0xf0) << 4)
                    | u16::from(p[2] & 0xf0)
                    | u16::from(p[3] >> 4)
            };
            let morton = (x & 1)
                | ((y & 1) << 1)
                | ((x & 2) << 1)
                | ((y & 2) << 2)
                | ((x & 4) << 2)
                | ((y & 4) << 3);
            let index = (((y / 8) * (w / 8) + x / 8) * 64 + morton) as usize * 2;
            put16(&mut out, index, color);
        }
    }
    out
}
fn make_smdh(mut opts: Options, dir: &Path) -> Result<String> {
    let icon = opts.required("i", "icon")?;
    let output = opts.required("o", "output")?;
    let short = opts.take("s", "shorttitle").unwrap_or_default();
    let long = opts.take("l", "longtitle").unwrap_or_default();
    let publisher = opts.take("p", "publisher").unwrap_or_default();
    let languages = [
        ("j", "japanese"),
        ("e", "english"),
        ("f", "french"),
        ("g", "german"),
        ("i", "italian"),
        ("s", "spanish"),
        ("sc", "simplifiedchinese"),
        ("k", "korean"),
        ("d", "dutch"),
        ("p", "portuguese"),
        ("r", "russian"),
        ("tc", "traditionalchinese"),
    ];
    let mut out = vec![0; 0x36c0];
    out[..4].copy_from_slice(b"SMDH");
    let mut found = [false; 3];
    for i in 0..16 {
        let titles = if let Some((s, l)) = languages.get(i) {
            [
                opts.take(&format!("{s}s"), &format!("{l}shorttitle"))
                    .unwrap_or_else(|| short.clone()),
                opts.take(&format!("{s}l"), &format!("{l}longtitle"))
                    .unwrap_or_else(|| long.clone()),
                opts.take(&format!("{s}p"), &format!("{l}publisher"))
                    .unwrap_or_else(|| publisher.clone()),
            ]
        } else {
            [short.clone(), long.clone(), publisher.clone()]
        };
        let start = 8 + i * 512;
        for (n, (offset, length)) in [(0, 128), (128, 256), (384, 128)].into_iter().enumerate() {
            let title = &titles[n];
            found[n] |= !title.is_empty();
            let words: Vec<_> = title.encode_utf16().collect();
            ensure!(words.len() * 2 <= length, "SMDH title is too long");
            for (j, c) in words.iter().enumerate() {
                put16(&mut out, start + offset + j * 2, *c);
            }
        }
    }
    ensure!(
        found.into_iter().all(|b| b),
        "SMDH requires short title, long title, and publisher"
    );
    let regions = opts
        .take("r", "regions")
        .unwrap_or_else(|| "regionfree".into());
    let mut mask = 0;
    for region in regions.split(',') {
        mask |= match region {
            "regionfree" => 0x7fff_ffff,
            "japan" => 1,
            "northamerica" => 2,
            "europe" => 4,
            "australia" => 8,
            "china" => 16,
            "korea" => 32,
            "taiwan" => 64,
            _ => bail!("Unknown region: {region}"),
        };
    }
    put32(&mut out, 0x2018, mask);
    let flags = opts
        .take("f", "flags")
        .unwrap_or_else(|| "visible,allow3d,recordusage".into());
    let mut mask = 0;
    for flag in flags.split(',').filter(|s| !s.is_empty()) {
        mask |= match flag {
            "visible" => 1,
            "autoboot" => 2,
            "allow3d" => 4,
            "requireeula" => 8,
            "autosave" => 16,
            "extendedbanner" => 32,
            "ratingrequired" => 64,
            "savedata" => 128,
            "recordusage" => 256,
            "nosavebackups" => 1024,
            "new3ds" => 4096,
            _ => bail!("Unknown flag: {flag}"),
        };
    }
    put32(&mut out, 0x2028, mask);
    let n = opts.number("mmid", "matchmakerid", 0)?;
    put32(&mut out, 0x201c, n);
    let n = opts
        .take("mmbid", "matchmakerbitid")
        .unwrap_or_else(|| "0".into())
        .parse::<u64>()
        .context("Invalid matchmaker bit ID")?;
    out[0x2020..0x2028].copy_from_slice(&n.to_le_bytes());
    let n = opts.number("ev", "eulaversion", 0)?;
    ensure!(n <= u16::MAX as u32, "EULA version exceeds u16");
    put16(&mut out, 0x202c, n as u16);
    let n = opts.number("obf", "optimalbannerframe", 0)?;
    put32(&mut out, 0x2030, n);
    let n = opts.number("spid", "streetpassid", 0)?;
    put32(&mut out, 0x2034, n);
    for (slot, s, l) in [
        (0, "cer", "cero"),
        (1, "er", "esrb"),
        (3, "ur", "usk"),
        (4, "pgr", "pegigen"),
        (6, "ppr", "pegiptr"),
        (7, "pbr", "pegibbfc"),
        (8, "cor", "cob"),
        (9, "gr", "grb"),
        (10, "cgr", "cgsrr"),
    ] {
        let n = opts.number(s, l, 0)?;
        ensure!(n <= 255, "Rating exceeds one byte");
        out[0x2008 + slot] = n as u8;
    }
    opts.finish()?;
    let icon = load_image(&resolve(dir, &icon), 48, 48)?;
    let small = RgbaImage::from_fn(24, 24, |x, y| {
        let mut p = [0u32; 4];
        for dy in 0..2 {
            for dx in 0..2 {
                for (i, c) in icon.get_pixel(x * 2 + dx, y * 2 + dy).0.iter().enumerate() {
                    p[i] += u32::from(*c);
                }
            }
        }
        image::Rgba(p.map(|c| (c / 4) as u8))
    });
    out[0x2040..0x24c0].copy_from_slice(&tiled(&small, true));
    out[0x24c0..].copy_from_slice(&tiled(&icon, true));
    fs::write(resolve(dir, &output), out)?;
    Ok(format!("Created SMDH \"{output}\".\n"))
}
fn resolve(dir: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.into()
    } else {
        dir.join(path)
    }
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(
        fs::metadata(path)
            .with_context(|| format!("Read {}", path.display()))?
            .len()
            <= limit,
        "Input file is too large: {}",
        path.display()
    );
    Ok(fs::read(path)?)
}

struct Options {
    values: BTreeMap<String, String>,
}
impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut values = BTreeMap::new();
        ensure!(
            args.len().is_multiple_of(2),
            "Every option requires a value"
        );
        for pair in args.chunks_exact(2) {
            ensure!(
                pair[0].starts_with('-'),
                "Expected an option, got {}",
                pair[0]
            );
            let key = pair[0].trim_start_matches('-').to_string();
            ensure!(
                !key.is_empty() && values.insert(key, pair[1].clone()).is_none(),
                "Duplicate or invalid option: {}",
                pair[0]
            );
        }
        Ok(Self { values })
    }
    fn take(&mut self, short: &str, long: &str) -> Option<String> {
        let s = self.values.remove(short);
        let l = self.values.remove(long);
        s.or(l)
    }
    fn required(&mut self, short: &str, long: &str) -> Result<String> {
        self.take(short, long)
            .filter(|s| !s.is_empty())
            .with_context(|| format!("Missing --{long}"))
    }
    fn number(&mut self, short: &str, long: &str, default: u32) -> Result<u32> {
        self.take(short, long)
            .map(|s| s.parse().with_context(|| format!("Invalid --{long}")))
            .unwrap_or(Ok(default))
    }
    fn finish(self) -> Result<()> {
        ensure!(
            self.values.is_empty(),
            "Unknown options: {}",
            self.values.keys().cloned().collect::<Vec<_>>().join(", ")
        );
        Ok(())
    }
}
