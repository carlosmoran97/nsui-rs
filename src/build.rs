use crate::{
    artwork,
    catalog::{self, Engine, Layout},
    container, patch,
    project::Project,
    rom, smdh,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Runtime {
    pub root: PathBuf,
}
impl Runtime {
    pub fn discover(root: Option<PathBuf>) -> Result<Self> {
        let exe = std::env::current_exe()?;
        let mut candidates = vec![];
        if let Some(root) = root {
            candidates.push(root);
        }
        if let Some(root) = std::env::var_os("NSUI_RESOURCE_DIR") {
            candidates.push(PathBuf::from(root));
        }
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("../Resources"));
            candidates.push(dir.to_path_buf());
        }
        candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        for root in candidates {
            if root.join("assets/icon_bin_template.bin").is_file() {
                return Ok(Self {
                    root: fs::canonicalize(root)?,
                });
            }
        }
        anyhow::bail!(
            "Cannot locate NSUI resources. Import your local EXE with nsui import-resources, or set NSUI_RESOURCE_DIR to the folder containing assets/."
        )
    }
    pub fn asset(&self, name: &str) -> PathBuf {
        self.root.join("assets").join(name)
    }
    pub fn bytes(&self, name: &str) -> Result<Vec<u8>> {
        fs::read(self.asset(name)).with_context(|| format!("Missing NSUI resource: {name}"))
    }
    pub fn text(&self, name: &str) -> Result<String> {
        fs::read_to_string(self.asset(name))
            .with_context(|| format!("Missing NSUI resource: {name}"))
    }
    pub fn doctor(&self) -> Result<Vec<String>> {
        let mut result = vec![];
        for name in ["3dstool", "makerom", "ctrtool", "bannertool"] {
            helper(name, &["--help".into()], &self.root)
                .with_context(|| format!("Check Rust {name} implementation"))?;
            result.push(format!(
                "{name}: Rust implementation linked; no external executable"
            ));
        }
        let mut count = 0;
        for plat in catalog::PLATFORMS {
            for e in plat.engines {
                ensure!(
                    self.asset(&format!("base_cia_{}.cia", e.asset)).is_file(),
                    "Missing base for {} / {}",
                    plat.id,
                    e.id
                );
                count += 1;
            }
        }
        result.push(format!(
            "{} platforms, {count} engine choices; resources found",
            catalog::PLATFORMS.len()
        ));
        Ok(result)
    }
}

#[derive(Debug, Serialize)]
pub struct GbaSaveConfig {
    pub footer_type: u8,
    pub sd_save_size: u64,
}

#[derive(Debug, Serialize)]
pub struct BuildReport {
    pub output: PathBuf,
    pub platform: String,
    pub engine: String,
    pub title: String,
    pub rom_sha256: String,
    pub patched_rom_sha256: String,
    pub base_sha256: String,
    pub cia_sha256: String,
    pub cia: container::CiaInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gba_save: Option<GbaSaveConfig>,
    pub warnings: Vec<String>,
    pub hardware_tested: bool,
}
pub fn export(
    p: &Project,
    runtime: &Runtime,
    output: &Path,
    overwrite: bool,
    log: &mut dyn FnMut(String),
) -> Result<BuildReport> {
    p.validate()?;
    ensure!(
        output
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cia")),
        "Output must have a .cia extension"
    );
    ensure!(
        overwrite || !output.exists(),
        "Output exists; choose a new path or use --overwrite"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(parent.is_dir(), "Output directory does not exist");
    let parent = fs::canonicalize(parent)?;
    let output = parent.join(output.file_name().context("Missing output filename")?);
    let mut input_paths = Vec::new();
    for path in std::iter::once(&p.rom).chain(p.patches.iter()).chain(
        [
            &p.icon,
            &p.banner_image,
            &p.banner_audio,
            &p.banner_binary,
            &p.bios,
            &p.bottom_image,
        ]
        .into_iter()
        .filter_map(|x| x.as_ref()),
    ) {
        let path = fs::canonicalize(path)?;
        ensure!(path != output, "Output cannot replace an input file");
        input_paths.push(path);
    }
    let platform = catalog::platform(&p.platform)?;
    let engine = platform.engine(&p.engine)?;
    let info = rom::inspect(&p.rom, Some(&p.platform))?;
    log(format!(
        "{} · {} · {:016X}",
        platform.name,
        engine.name,
        p.title_id()?
    ));
    for warning in &info.warnings {
        log(format!("Note: {warning}"));
    }
    let original = rom::read(&p.rom)?;
    let mut data = original.clone();
    for path in &p.patches {
        log(format!("Applying IPS: {}", path.display()));
        data = patch::apply_ips(
            &data,
            &fs::read(path)?,
            if engine.layout == Layout::GbaVc {
                32 * 1024 * 1024
            } else {
                rom::MAX_ROM_SIZE as usize
            },
        )?;
    }
    let patched_hash = format!("{:x}", Sha256::digest(&data));
    let temp = tempfile::Builder::new().prefix("nsui-build-").tempdir()?;
    let work_path = if std::env::var_os("NSUI_KEEP_BUILD").is_some() {
        temp.keep()
    } else {
        temp.path().to_path_buf()
    };
    let work = work_path.as_path();
    log(format!("Build workspace: {}", work.display()));
    let base = runtime.bytes(&format!("base_cia_{}.cia", engine.asset))?;
    let base_hash = format!("{:x}", Sha256::digest(&base));
    log("Extracting base application".into());
    fs::write(work.join("base.cxi"), container::first_content(&base)?)?;
    run(
        runtime,
        "3dstool",
        work,
        &[
            "-xtf",
            "cxi",
            "base.cxi",
            "--header",
            "header.bin",
            "--exh",
            "exheader.bin",
            "--exefs",
            "exefs.bin",
            "--romfs",
            "romfs.bin",
            "--logo",
            "logo.bin",
            "--plain",
            "plain.bin",
        ],
        log,
    )?;
    run(
        runtime,
        "3dstool",
        work,
        &[
            "-xtf",
            "exefs",
            "exefs.bin",
            "--exefs-dir",
            "exefs",
            "--header",
            "exefs-header.bin",
        ],
        log,
    )?;
    run(
        runtime,
        "3dstool",
        work,
        &["-xtf", "romfs", "romfs.bin", "--romfs-dir", "romfs"],
        log,
    )?;
    fs::create_dir_all(work.join("romfs"))?;
    log("Injecting ROM and settings".into());
    let gba_save = inject(p, runtime, engine, &data, work)?;
    if let Some(save) = &gba_save {
        log(format!(
            "GBA save type {} · SD save allocation {} bytes (0x{:X})",
            save.footer_type, save.sd_save_size, save.sd_save_size
        ));
    }
    log("Generating HOME Menu artwork".into());
    let default = artwork::default_banner(&p.short_title, platform.name);
    let icon = if let Some(path) = &p.icon {
        artwork::fit(&artwork::load(path)?, 48, 48)
    } else {
        artwork::fit(&default, 48, 48)
    };
    let icon = smdh::create(
        p,
        &runtime.bytes("icon_bin_template.bin")?,
        &icon,
        engine.layout == Layout::Retroarch,
    )?;
    fs::write(work.join("exefs/icon.icn"), icon)?;
    if let Some(path) = &p.banner_binary {
        let bytes = fs::read(path)?;
        ensure!(
            bytes.starts_with(b"CBMD"),
            "Imported banner must start with CBMD"
        );
        fs::write(work.join("exefs/banner.bnr"), bytes)?;
    } else {
        let banner = if let Some(path) = &p.banner_image {
            artwork::fit(&artwork::load(path)?, 256, 128)
        } else {
            default
        };
        banner.save(work.join("banner.png"))?;
        if let Some(path) = &p.banner_audio {
            let bytes = fs::read(path)?;
            ensure!(
                bytes.starts_with(b"RIFF") || bytes.starts_with(b"OggS"),
                "Banner audio must be WAV or OGG"
            );
            fs::write(work.join("sound.wav"), bytes)?;
        } else {
            fs::write(work.join("sound.wav"), silent_wav())?;
        }
        run(
            runtime,
            "bannertool",
            work,
            &[
                "makebanner",
                "-i",
                "banner.png",
                "-a",
                "sound.wav",
                "-o",
                "exefs/banner.bnr",
            ],
            log,
        )?;
    }
    update_ids(p, work)?;
    log("Rebuilding RomFS, ExeFS, and application".into());
    run(
        runtime,
        "3dstool",
        work,
        &["-ctf", "romfs", "new-romfs.bin", "--romfs-dir", "romfs"],
        log,
    )?;
    run(
        runtime,
        "3dstool",
        work,
        &[
            "-ctf",
            "exefs",
            "new-exefs.bin",
            "--exefs-dir",
            "exefs",
            "--header",
            "exefs-header.bin",
        ],
        log,
    )?;
    let mut cxi_args = vec![
        "-ctf",
        "cxi",
        "new.cxi",
        "--header",
        "header.bin",
        "--exh",
        "exheader.bin",
        "--exefs",
        "new-exefs.bin",
        "--romfs",
        "new-romfs.bin",
        "--not-encrypt",
    ];
    if work.join("logo.bin").is_file() {
        cxi_args.extend(["--logo", "logo.bin"]);
    }
    if work.join("plain.bin").is_file() {
        cxi_args.extend(["--plain", "plain.bin"]);
    }
    run(runtime, "3dstool", work, &cxi_args, log)?;
    let version = ((u16::from(p.version[0]) << 10)
        | (u16::from(p.version[1]) << 4)
        | u16::from(p.version[2]))
    .to_string();
    run(
        runtime,
        "makerom",
        work,
        &[
            "-f",
            "cia",
            "-ignoresign",
            "-ver",
            &version,
            "-content",
            "new.cxi:0:0",
            "-o",
            "result.cia",
        ],
        log,
    )?;
    log("Verifying CIA content and NCCH hashes".into());
    let result = fs::read(work.join("result.cia")).context("makerom did not create a CIA")?;
    let cia = container::parse(&result, true)?;
    nsui_ctrtool::inspect_cia(&result, true)
        .context("Verify Rust-built CIA ticket/TMD metadata, content and filesystem hashes")?;
    ensure!(
        cia.title_id == format!("{:016X}", p.title_id()?),
        "Exported title ID does not match the project"
    );
    ensure!(
        cia.version == p.version.map(u16::from),
        "Exported version does not match the project"
    );
    let report = BuildReport {
        output: output.clone(),
        platform: p.platform.clone(),
        engine: p.engine.clone(),
        title: p.short_title.clone(),
        rom_sha256: format!("{:x}", Sha256::digest(&original)),
        patched_rom_sha256: patched_hash,
        base_sha256: base_hash,
        cia_sha256: format!("{:x}", Sha256::digest(&result)),
        cia,
        gba_save,
        warnings: info.warnings,
        hardware_tested: false,
    };
    let mut staged = tempfile::NamedTempFile::new_in(&parent)?;
    std::io::Write::write_all(&mut staged, &result)?;
    staged.as_file().sync_all()?;
    if overwrite {
        staged.persist(&output).map_err(|e| e.error)?;
    } else {
        staged.persist_noclobber(&output).map_err(|e| e.error)?;
    }
    // A report error must not misreport a completed CIA export as failed.
    let report_path = output.with_extension("cia.build.json");
    let report_result = (|| -> Result<()> {
        ensure!(
            !input_paths.contains(&report_path),
            "Build report path coincides with an input file"
        );
        let mut report_file = tempfile::NamedTempFile::new_in(&parent)?;
        serde_json::to_writer_pretty(&mut report_file, &report)?;
        report_file.as_file().sync_all()?;
        report_file.persist(&report_path).map_err(|e| e.error)?;
        Ok(())
    })();
    match report_result {
        Ok(()) => log(format!("Build report: {}", report_path.display())),
        Err(e) => log(format!(
            "CIA exported, but the build report could not be saved: {e}"
        )),
    }
    log(format!(
        "Exported {} ({} bytes)",
        output.display(),
        result.len()
    ));
    Ok(report)
}
fn run(
    runtime: &Runtime,
    tool: &str,
    work: &Path,
    args: &[&str],
    log: &mut dyn FnMut(String),
) -> Result<()> {
    log(format!("{tool} {}", args.join(" ")));
    let _ = runtime;
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let messages = helper(tool, &args, work).with_context(|| format!("Rust {tool}"))?;
    if !messages.trim().is_empty() {
        log(messages.trim().to_string());
    }
    Ok(())
}

/// Invoke an in-process Rust port, without changing process-wide cwd.
pub fn helper(name: &str, args: &[String], working_dir: &Path) -> Result<String> {
    match name {
        "3dstool" => nsui_3dstool::run(args, working_dir),
        "makerom" => nsui_makerom::run(args, working_dir),
        "bannertool" => nsui_bannertool::run(args, working_dir),
        "ctrtool" => nsui_ctrtool::run(args, working_dir),
        _ => anyhow::bail!("Unknown Rust helper: {name}"),
    }
}
fn inject(
    p: &Project,
    r: &Runtime,
    e: Engine,
    data: &[u8],
    work: &Path,
) -> Result<Option<GbaSaveConfig>> {
    let dir = work.join("romfs");
    let mut gba_save = None;
    match e.layout {
        Layout::GbaVc => {
            ensure!(
                data.len() >= 0xc0 && data.len() <= 32 * 1024 * 1024,
                "Patched GBA ROM must be 192 bytes–32 MiB"
            );
            let size = data.len().next_power_of_two().max(1024 * 1024);
            let mut out = vec![0; size + 864];
            out[..data.len()].copy_from_slice(data);
            let mut footer = r.bytes("code_bin_footer_gba.bin")?;
            ensure!(footer.len() == 864, "Invalid GBA footer template");
            let len = (size as u32).to_le_bytes();
            for offset in [4, 824, 836] {
                footer[offset..offset + 4].copy_from_slice(&len);
            }
            footer[858..860].copy_from_slice(&len[2..4]);
            footer[8] = match p.gba_save_type {
                Some(n) => n,
                None => rom::gba_save_flag(data)?,
            };
            // AGB_FIRM's SD file holds two copies of the save, each with a
            // 0x200-byte header. The base's 0x30000 allocation is too small for
            // 128 KiB Flash. Original NSUI sets exheader[0x1c0] to 0x40400 for
            // these games (frmGBAInject.cs:1235); use the effective footer type
            // so overrides and IPS-patched save libraries get the same size.
            let sd_save_size = if (10..=13).contains(&footer[8]) {
                2 * (0x200 + 0x20000u64)
            } else {
                0x30000
            };
            let mut exheader = fs::read(work.join("exheader.bin"))?;
            ensure!(exheader.len() >= 0x800, "Truncated GBA exheader");
            exheader[0x1c0..0x1c8].copy_from_slice(&sd_save_size.to_le_bytes());
            fs::write(work.join("exheader.bin"), exheader)?;
            gba_save = Some(GbaSaveConfig {
                footer_type: footer[8],
                sd_save_size,
            });
            footer[32] = 255 - p.gba_ghosting;
            if p.gba_original_colors {
                let colors = r.bytes("code_bin_gba_color_patch_original.bin")?;
                ensure!(36 + colors.len() <= footer.len(), "Invalid GBA color table");
                footer[36..36 + colors.len()].copy_from_slice(&colors);
            }
            out[size..].copy_from_slice(&footer);
            fs::write(work.join("exefs/code.bin"), out)?;
        }
        Layout::NesVc => {
            fs::create_dir_all(dir.join("rom"))?;
            fs::write(dir.join("rom/rom.bin"), rom::nes_vc(data)?)?;
            let mut config = r.text("config_ini_nes_vc_new.txt")?;
            config = config
                .replace("Width = XXX", &format!("Width = {}", p.screen_size[0]))
                .replace("Height = XXX", &format!("Height = {}", p.screen_size[1]));
            for key in ["DarkEnable0", "ClipUp", "ClipDown", "ClipLeft", "ClipRight"] {
                config = config.replace(&format!("{key} = X"), &format!("{key} = 0"));
            }
            fs::write(dir.join("config.ini"), config)?;
        }
        Layout::GbVc => {
            ensure!(data.len() >= 0x150, "Truncated Game Boy ROM");
            fs::create_dir_all(dir.join("rom"))?;
            fs::write(dir.join("rom/rom.bin"), data)?;
            // Preserve the base's complete palette and emulator options.
            let cfg = dir.join("config.ini");
            if cfg.is_file() {
                let text = fs::read(&cfg)?;
                fs::write(cfg, set_ini_dimensions(&text, p.screen_size))?;
            }
        }
        Layout::Retroarch | Layout::Snes9x | Layout::Virtuanes => {
            let ext = p
                .rom
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("bin")
                .to_ascii_lowercase();
            ensure!(
                ext.bytes().all(|b| b.is_ascii_alphanumeric()),
                "Invalid ROM extension"
            );
            let rom_name = format!("rom.{ext}");
            fs::write(dir.join(&rom_name), data)?;
            if p.platform == "psx" && ext == "cue" {
                copy_cue_tracks(&p.rom, &dir)?;
            }
            let name = format!(
                "{}_{:05x}_{}",
                p.platform,
                (p.title_id()? >> 8) & 0xfffff,
                safe_name(&p.short_title)
            );
            fs::write(dir.join("internal_name.txt"), &name)?;
            fs::write(dir.join("rom_path.txt"), format!("romfs:/{rom_name}"))?;
            if let Some(bios) = e.bios {
                let bytes = fs::read(p.bios.as_ref().context("Missing BIOS")?)?;
                if bios == "gba_bios.bin" {
                    ensure!(bytes.len() == 16384, "GBA BIOS must be exactly 16 KiB");
                }
                fs::write(dir.join(bios), &bytes)?;
                if p.platform == "psx" {
                    for name in ["scph5500.bin", "scph5502.bin"] {
                        fs::write(dir.join(name), &bytes)?;
                    }
                }
            }
            if let Some(path) = &p.bottom_image {
                fs::write(
                    dir.join("bottom.bin"),
                    artwork::bottom(&artwork::load(path)?),
                )?;
            }
            if e.layout == Layout::Retroarch {
                fs::write(dir.join("retroarch.cfg"), retro_config(p, r, &name)?)?;
                let mut core = String::new();
                for (key, value) in &p.core_options {
                    core.push_str(&format!("{key} = \"{value}\"\n"));
                }
                if !core.is_empty() {
                    fs::write(dir.join("retroarch-core-options.cfg"), core)?;
                }
            } else {
                standalone_config(p, r, e, &dir, &rom_name)?;
            }
        }
    }
    Ok(gba_save)
}
fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(48)
        .collect()
}
fn retro_config(p: &Project, r: &Runtime, name: &str) -> Result<String> {
    let cfg = r.text("retroarch_cfg.txt")?.replace(
        "sdmc:/retroarch/forwarders/ABCD",
        &format!("sdmc:/nsui_formwarders_data/{name}"),
    );
    let [w, h] = p.screen_size;
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (key, value) in [
        ("video_smooth", p.smooth.to_string()),
        ("rewind_enable", p.rewind.to_string()),
        ("savestate_auto_save", p.auto_save.to_string()),
        ("savestate_auto_load", p.auto_save.to_string()),
        ("aspect_ratio_index", "22".into()),
        ("custom_viewport_width", w.to_string()),
        ("custom_viewport_height", h.to_string()),
        ("custom_viewport_x", ((400 - w) / 2).to_string()),
        ("custom_viewport_y", ((240 - h) / 2).to_string()),
    ] {
        values.insert(key.into(), value);
    }
    for (button, index) in [
        ("b", 0),
        ("y", 1),
        ("select", 2),
        ("start", 3),
        ("up", 4),
        ("down", 5),
        ("left", 6),
        ("right", 7),
        ("a", 8),
        ("x", 9),
        ("l", 10),
        ("r", 11),
        ("l2", 12),
        ("r2", 13),
        ("l3", 14),
        ("r3", 15),
    ] {
        values.insert(
            format!("input_player1_{button}_btn"),
            p.button_map
                .get(button)
                .copied()
                .unwrap_or(index)
                .to_string(),
        );
    }
    Ok(cfg
        .lines()
        .map(|line| {
            let key = line.split('=').next().unwrap_or("").trim();
            if let Some(value) = values.remove(key) {
                format!("{key} = \"{value}\"")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n")
}
fn standalone_config(
    p: &Project,
    r: &Runtime,
    e: Engine,
    dir: &Path,
    rom_name: &str,
) -> Result<()> {
    let snes = e.layout == Layout::Snes9x;
    let prefix = if snes { "snes9x_3ds" } else { "virtuanes" };
    let global = if snes {
        "template_snes9x_3ds_cfg.txt"
    } else {
        "template_virtuanes_3ds_cfg.txt"
    };
    for (template, output) in [
        (
            global.into(),
            if snes {
                "snes9x_3ds.cfg"
            } else {
                "virtuanes_3ds.cfg"
            },
        ),
        (format!("template_{prefix}_rom_cfg.txt"), "rom.cfg"),
    ] {
        let text = r.text(&template)?;
        let mut cfg = String::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                cfg.push_str(line);
                cfg.push('\n');
                continue;
            };
            let value = if key == "ROM" {
                rom_name.to_string()
            } else if value == "X" {
                match key {
                    "Vol" => "4".into(),
                    "ScreenStretch" => {
                        if p.screen_size[0] == 400 {
                            "2".into()
                        } else if p.screen_size == [256, 224] {
                            "0".into()
                        } else {
                            "6".into()
                        }
                    }
                    "AutoSavestate" => u8::from(p.auto_save).to_string(),
                    "SRAMInterval" => "1".into(),
                    "ForceSRAMWrite" => "1".into(),
                    "ButtonMapA_0" => if snes { 128 } else { 1 }.to_string(),
                    "ButtonMapB_0" => if snes { 32768 } else { 2 }.to_string(),
                    "ButtonMapX_0" => if snes { 64 } else { 0 }.to_string(),
                    "ButtonMapY_0" => if snes { 16384 } else { 0 }.to_string(),
                    "ButtonMapL_0" => if snes { 32 } else { 0 }.to_string(),
                    "ButtonMapR_0" => if snes { 16 } else { 0 }.to_string(),
                    "ButtonMapSELECT_0" => if snes { 8192 } else { 4 }.to_string(),
                    "ButtonMapSTART_0" => if snes { 4096 } else { 8 }.to_string(),
                    "ButtonMappingOpenEmulatorMenu_0" | "ButtonMappingOpenEmulatorMenu" => {
                        "1024".into()
                    }
                    _ => "0".into(),
                }
            } else {
                value.to_string()
            };
            cfg.push_str(&format!("{key}={value}\n"));
        }
        fs::write(dir.join(output), cfg)?;
    }
    Ok(())
}
fn set_ini_dimensions(text: &[u8], size: [u32; 2]) -> Vec<u8> {
    // Some NSUI bases have Shift-JIS comments. Update ASCII keys without changing encoding.
    let mut out = Vec::new();
    for line in text.split_inclusive(|b| *b == b'\n') {
        let key = line
            .split(|b| *b == b'=')
            .next()
            .unwrap_or_default()
            .trim_ascii();
        match key {
            b"Width" => out.extend_from_slice(format!("Width = {}\n", size[0]).as_bytes()),
            b"Height" => out.extend_from_slice(format!("Height = {}\n", size[1]).as_bytes()),
            _ => out.extend_from_slice(line),
        }
    }
    out
}
fn copy_cue_tracks(cue: &Path, dir: &Path) -> Result<()> {
    let parent = fs::canonicalize(cue)?
        .parent()
        .context("CUE parent")?
        .to_path_buf();
    let text = fs::read_to_string(cue).context("CUE must be UTF-8")?;
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim();
        if line
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("FILE "))
        {
            let rest = line[5..].trim();
            let name = if let Some(rest) = rest.strip_prefix('"') {
                rest.split('"').next().unwrap_or("")
            } else {
                rest.split_whitespace().next().unwrap_or("")
            };
            let path = Path::new(name);
            ensure!(
                !name.is_empty()
                    && path.components().count() == 1
                    && !name.contains(['\\', '/'])
                    && path.is_relative(),
                "CUE tracks must be files beside the CUE (no subdirectories)"
            );
            let src = fs::canonicalize(parent.join(path))
                .with_context(|| format!("Missing CUE track: {name}"))?;
            ensure!(
                src.parent() == Some(parent.as_path()),
                "CUE track points outside the ROM folder"
            );
            ensure!(
                !dir.join(path).exists(),
                "CUE track collides with an injected file: {name}"
            );
            fs::copy(src, dir.join(path))?;
            count += 1;
        }
    }
    ensure!(count > 0, "CUE contains no FILE records");
    Ok(())
}
fn update_ids(p: &Project, work: &Path) -> Result<()> {
    let id = p.title_id()?.to_le_bytes();
    let mut exh = fs::read(work.join("exheader.bin"))?;
    ensure!(exh.len() >= 0x800, "Truncated exheader");
    for offset in [0x1c8, 0x200, 0x600] {
        exh[offset..offset + 8].copy_from_slice(&id);
    }
    fs::write(work.join("exheader.bin"), exh)?;
    let mut hdr = fs::read(work.join("header.bin"))?;
    ensure!(hdr.len() >= 0x200, "Truncated NCCH header");
    for offset in [0x108, 0x118] {
        hdr[offset..offset + 8].copy_from_slice(&id);
    }
    let product = format!("{}-P-{}", p.platform.to_uppercase(), p.product_code);
    ensure!(product.len() <= 16, "Product code is too long");
    hdr[0x150..0x160].fill(0);
    hdr[0x150..0x150 + product.len()].copy_from_slice(product.as_bytes());
    fs::write(work.join("header.bin"), hdr)?;
    Ok(())
}
fn silent_wav() -> Vec<u8> {
    let size = 2205u32 * 2;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&22050u32.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav.resize(44 + size as usize, 0);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_128k_injection_expands_save_allocation_without_private_assets() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("assets")).unwrap();
        fs::create_dir(temp.path().join("exefs")).unwrap();
        fs::write(temp.path().join("assets/code_bin_footer_gba.bin"), [0; 864]).unwrap();
        let runtime = Runtime {
            root: temp.path().to_path_buf(),
        };
        let engine = catalog::platform("gba").unwrap().engine("vc").unwrap();
        let mut data = vec![0; 1024];
        data[0x200..0x20c].copy_from_slice(b"FLASH1M_V103");
        for override_type in [None, Some(10), Some(11), Some(12), Some(13), Some(9)] {
            let p = Project {
                gba_save_type: override_type,
                gba_original_colors: false,
                ..Project::default()
            };
            let mut expected = vec![0xa5; 0x800];
            expected[0x1c0..0x1c8].copy_from_slice(&0x30000u64.to_le_bytes());
            fs::write(temp.path().join("exheader.bin"), &expected).unwrap();
            let save = inject(&p, &runtime, engine, &data, temp.path())
                .unwrap()
                .unwrap();
            let allocation = if override_type == Some(9) {
                0x30000u64
            } else {
                0x40400
            };
            expected[0x1c0..0x1c8].copy_from_slice(&allocation.to_le_bytes());
            assert_eq!(
                fs::read(temp.path().join("exheader.bin")).unwrap(),
                expected
            );
            assert_eq!(save.sd_save_size, allocation);
        }
    }
}
