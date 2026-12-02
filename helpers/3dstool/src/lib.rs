//! Pure Rust translation of the unencrypted filesystem build path in dnasdw/3dstool.
//! No native binaries, FFI, downloaded keys, or subprocesses are used by this crate.
mod exefs;
mod ncch;
mod romfs;
mod util;

use anyhow::{Result, bail, ensure};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub use exefs::{create_exefs, extract_exefs};
pub use ncch::{create_ncch, extract_ncch};
pub use romfs::{create_romfs, extract_romfs, verify_romfs};

#[derive(Default)]
struct Options {
    extract: bool,
    create: bool,
    decompress: bool,
    kind: Option<String>,
    file: Option<PathBuf>,
    paths: BTreeMap<String, PathBuf>,
}

/// Execute the subset of 3dstool's CLI used by NSUI, resolving paths against `working_dir`.
pub fn run(args: &[String], working_dir: &Path) -> Result<String> {
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        return Ok("3dstool (NSUI Rust)\nUsage: 3dstool -xtf|-ctf cxi|cfa|exefs|romfs FILE [options]\nSupported: --header --exh --logo --plain --exefs --romfs --exefs-dir --romfs-dir --not-encrypt\nUnencrypted containers only. ExeFS -u supports BLZ decompression.\n".into());
    }
    let o = parse(args, working_dir)?;
    let file = o
        .file
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Missing -f/--file"))?;
    match (o.kind.as_deref(), o.extract) {
        (Some("cxi" | "cfa" | "exec" | "data"), true) => extract_ncch(file, &o.paths)?,
        (Some("cxi" | "cfa" | "exec" | "data"), false) => create_ncch(file, &o.paths)?,
        (Some("exefs"), true) => extract_exefs(
            file,
            o.paths.get("exefs-dir").map(PathBuf::as_path),
            o.paths.get("header").map(PathBuf::as_path),
            o.decompress,
        )?,
        (Some("exefs"), false) => create_exefs(
            file,
            required(&o.paths, "exefs-dir")?,
            required(&o.paths, "header")?,
        )?,
        (Some("romfs"), true) => extract_romfs(file, required(&o.paths, "romfs-dir")?)?,
        (Some("romfs"), false) => create_romfs(file, required(&o.paths, "romfs-dir")?)?,
        (Some(other), _) => bail!(
            "Unsupported 3dstool format {other}; this Rust port supports unencrypted CXI/CFA, ExeFS and RomFS"
        ),
        _ => bail!("Missing -t/--type"),
    }
    Ok(format!(
        "{} {}: {}\n",
        if o.extract { "Extracted" } else { "Created" },
        o.kind.unwrap(),
        file.display()
    ))
}
fn required<'a>(paths: &'a BTreeMap<String, PathBuf>, key: &str) -> Result<&'a Path> {
    paths
        .get(key)
        .map(PathBuf::as_path)
        .ok_or_else(|| anyhow::anyhow!("Missing --{key}"))
}
fn parse(args: &[String], cwd: &Path) -> Result<Options> {
    let mut o = Options::default();
    let mut i = 0;
    let mut pending = Vec::new();
    while i < args.len() {
        let arg = &args[i];
        if arg.starts_with("--") {
            let name = arg.trim_start_matches('-');
            match name {
                "extract" => o.extract = true,
                "create" => o.create = true,
                "uncompress" => o.decompress = true,
                "verbose" | "not-encrypt" => {}
                "type" | "file" | "header" | "exh" | "extendedheader" | "logo" | "plain"
                | "exefs" | "romfs" | "exefs-dir" | "romfs-dir" => {
                    i += 1;
                    let value = args
                        .get(i)
                        .ok_or_else(|| anyhow::anyhow!("Missing value for {arg}"))?;
                    set_option(&mut o, name, value, cwd);
                }
                _ => bail!("Unsupported 3dstool option {arg}"),
            }
        } else if let Some(flags) = arg.strip_prefix('-') {
            ensure!(!flags.is_empty(), "Invalid option -");
            for c in flags.chars() {
                match c {
                    'x' => o.extract = true,
                    'c' => o.create = true,
                    'u' => o.decompress = true,
                    'v' => {}
                    't' => pending.push("type"),
                    'f' => pending.push("file"),
                    _ => bail!("Unsupported 3dstool flag -{c}"),
                }
            }
            for name in pending.drain(..) {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| anyhow::anyhow!("Missing {name} value"))?;
                set_option(&mut o, name, value, cwd);
            }
        } else {
            bail!("Unexpected argument {arg}");
        }
        i += 1;
    }
    ensure!(
        o.extract != o.create,
        "Choose exactly one of --extract or --create"
    );
    ensure!(
        !o.create || !o.decompress,
        "-u is only supported when extracting ExeFS"
    );
    Ok(o)
}
fn set_option(o: &mut Options, name: &str, value: &str, cwd: &Path) {
    if name == "type" {
        o.kind = Some(value.to_ascii_lowercase());
        return;
    }
    let p = Path::new(value);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    if name == "file" {
        o.file = Some(p);
    } else {
        o.paths.insert(
            if name == "extendedheader" {
                "exh"
            } else {
                name
            }
            .into(),
            p,
        );
    }
}
