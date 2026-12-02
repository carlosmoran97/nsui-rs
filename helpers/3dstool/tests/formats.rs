use nsui_3dstool::{
    create_exefs, create_ncch, create_romfs, extract_exefs, extract_ncch, extract_romfs,
    verify_romfs,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn fixture(dir: &Path) {
    fs::create_dir_all(dir.join("sub/nested")).unwrap();
    fs::create_dir_all(dir.join("another")).unwrap();
    for (n, b) in [
        ("Z.txt", b"last".as_slice()),
        ("a.txt", b"first"),
        ("zero.bin", b""),
        ("sub/odd.bin", b"12345678901234567"),
        ("sub/nested/cafe.txt", b"nested content"),
        ("another/file.bin", b"test"),
    ] {
        fs::write(dir.join(n), b).unwrap();
    }
}
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, p: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(p).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                visit(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().into(), fs::read(p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(dir, dir, &mut out);
    out
}
fn template(dir: &Path) -> PathBuf {
    let path = dir.join("exefs-header.bin");
    let mut h = vec![0; 512];
    for (i, name) in [".code", "icon", "banner", "logo"].iter().enumerate() {
        h[i * 16..i * 16 + name.len()].copy_from_slice(name.as_bytes());
    }
    fs::write(&path, h).unwrap();
    path
}
fn ncch_header(dir: &Path) -> PathBuf {
    let path = dir.join("header.bin");
    let mut h = vec![0; 512];
    h[0x100..0x104].copy_from_slice(b"NCCH");
    h[0x104..0x108].copy_from_slice(&0x100u32.to_le_bytes());
    h[0x1b0..0x1b4].copy_from_slice(&0x20u32.to_le_bytes());
    h[0x1b4..0x1b8].copy_from_slice(&0x80u32.to_le_bytes());
    h[0x18d] = 3;
    h[0x18f] = 4;
    fs::write(&path, h).unwrap();
    path
}

#[test]
fn romfs_roundtrip_and_full_hash_verification() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture(&root.join("input"));
    let file = root.join("romfs.bin");
    create_romfs(&file, &root.join("input")).unwrap();
    let mut bytes = fs::read(&file).unwrap();
    verify_romfs(&bytes).unwrap();
    extract_romfs(&file, &root.join("out")).unwrap();
    assert_eq!(files(&root.join("input")), files(&root.join("out")));
    bytes[0x1100] ^= 1;
    assert!(verify_romfs(&bytes).is_err());
}
#[test]
fn empty_romfs_is_valid() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("empty")).unwrap();
    let p = temp.path().join("empty.bin");
    create_romfs(&p, &temp.path().join("empty")).unwrap();
    verify_romfs(&fs::read(&p).unwrap()).unwrap();
    extract_romfs(&p, &temp.path().join("out")).unwrap();
    assert!(files(&temp.path().join("out")).is_empty());
}
#[test]
fn exefs_roundtrip_preserves_raw_code_and_hashes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = root.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("code.bin"),
        (0..12345).map(|n| (n % 251) as u8).collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(dir.join("icon.icn"), b"a small icon").unwrap();
    fs::write(dir.join("banner.bnr"), b"banner").unwrap();
    fs::write(dir.join("logo.darc.lz"), b"logo").unwrap();
    let h = template(root);
    let file = root.join("exefs.bin");
    create_exefs(&file, &dir, &h).unwrap();
    extract_exefs(
        &file,
        Some(&root.join("out")),
        Some(&root.join("out-header")),
        false,
    )
    .unwrap();
    assert_eq!(files(&dir), files(&root.join("out")));
    let mut bytes = fs::read(&file).unwrap();
    bytes[512] ^= 1;
    fs::write(&file, bytes).unwrap();
    assert!(extract_exefs(&file, Some(&root.join("bad")), None, false).is_err());
}
#[test]
fn ncch_roundtrip_has_valid_section_hashes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture(&root.join("source"));
    create_romfs(&root.join("romfs.bin"), &root.join("source")).unwrap();
    fs::create_dir(root.join("exe")).unwrap();
    fs::write(root.join("exe/code.bin"), vec![0x33; 4099]).unwrap();
    fs::write(root.join("exe/icon.icn"), b"icon").unwrap();
    fs::write(root.join("exe/banner.bnr"), b"banner").unwrap();
    fs::write(root.join("exe/logo.darc.lz"), b"logo").unwrap();
    create_exefs(&root.join("exefs.bin"), &root.join("exe"), &template(root)).unwrap();
    let mut paths = BTreeMap::from([
        ("header".into(), ncch_header(root)),
        ("romfs".into(), root.join("romfs.bin")),
        ("exefs".into(), root.join("exefs.bin")),
    ]);
    fs::write(root.join("exh.bin"), vec![0x22; 0x800]).unwrap();
    paths.insert("exh".into(), root.join("exh.bin"));
    create_ncch(&root.join("app.cxi"), &paths).unwrap();
    let c = fs::read(root.join("app.cxi")).unwrap();
    let u32at = |off| u32::from_le_bytes(c[off..off + 4].try_into().unwrap()) as usize;
    assert_eq!(
        &c[0x160..0x180],
        Sha256::digest(vec![0x22; 0x400]).as_slice()
    );
    for (o, s, h) in [(0x1a0, 0x1a8, 0x1c0), (0x1b0, 0x1b8, 0x1e0)] {
        let start = u32at(o) * 512;
        let len = u32at(s) * 512;
        assert_eq!(
            &c[h..h + 32],
            Sha256::digest(&c[start..start + len]).as_slice()
        );
    }
    fs::create_dir(root.join("out")).unwrap();
    let out = BTreeMap::from([
        ("romfs".into(), root.join("out/romfs.bin")),
        ("exefs".into(), root.join("out/exefs.bin")),
        ("exh".into(), root.join("out/exh.bin")),
    ]);
    extract_ncch(&root.join("app.cxi"), &out).unwrap();
    for n in ["exefs.bin", "romfs.bin", "exh.bin"] {
        assert_eq!(
            fs::read(root.join(n)).unwrap(),
            fs::read(root.join("out").join(n)).unwrap()
        );
    }
}
#[test]
fn malformed_inputs_return_errors_without_panics() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("bad.bin");
    for size in [0, 1, 4, 40, 91, 92, 511, 512, 8192] {
        fs::write(&file, vec![0xff; size]).unwrap();
        assert!(extract_romfs(&file, &temp.path().join("out")).is_err());
        assert!(extract_ncch(&file, &BTreeMap::new()).is_err());
        assert!(extract_exefs(&file, None, None, false).is_err());
    }
}
#[cfg(unix)]
#[test]
fn source_and_destination_symlinks_are_rejected() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("source")).unwrap();
    fs::write(root.join("file"), b"test").unwrap();
    symlink(root.join("file"), root.join("source/link")).unwrap();
    assert!(create_romfs(&root.join("out.bin"), &root.join("source")).is_err());
    fs::remove_file(root.join("source/link")).unwrap();
    fs::write(root.join("source/file"), b"test").unwrap();
    create_romfs(&root.join("out.bin"), &root.join("source")).unwrap();
    fs::create_dir(root.join("out")).unwrap();
    symlink(root.join("file"), root.join("out/file")).unwrap();
    assert!(extract_romfs(&root.join("out.bin"), &root.join("out")).is_err());
}

#[test]
#[ignore = "Requires locally retained original 3dstool reference binary"]
fn differential_romfs_and_exefs_match_native() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = root.join("tools/native/3dstool");
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path();
    fixture(&work.join("source"));
    let native = |args: &[&str]| {
        let out = std::process::Command::new(&binary)
            .args(args)
            .current_dir(work)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    native(&["-ctf", "romfs", "native.bin", "--romfs-dir", "source"]);
    create_romfs(&work.join("rust.bin"), &work.join("source")).unwrap();
    assert_eq!(
        fs::read(work.join("native.bin")).unwrap(),
        fs::read(work.join("rust.bin")).unwrap()
    );
    fs::create_dir(work.join("exe")).unwrap();
    for (n, b) in [
        ("code.bin", b"a code section".as_slice()),
        ("icon.icn", b"an icon"),
        ("banner.bnr", b"a banner"),
        ("logo.darc.lz", b"a logo"),
    ] {
        fs::write(work.join("exe").join(n), b).unwrap();
    }
    template(work);
    native(&[
        "-ctf",
        "exefs",
        "native-exefs.bin",
        "--exefs-dir",
        "exe",
        "--header",
        "exefs-header.bin",
    ]);
    create_exefs(
        &work.join("rust-exefs.bin"),
        &work.join("exe"),
        &work.join("exefs-header.bin"),
    )
    .unwrap();
    assert_eq!(
        fs::read(work.join("native-exefs.bin")).unwrap(),
        fs::read(work.join("rust-exefs.bin")).unwrap()
    );
}

#[test]
#[ignore = "Requires local NSUI base CIAs and original reference binary"]
fn differential_all_base_cxi_files_match_native() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = repo.join("tools/native/3dstool");
    let temp = tempfile::tempdir().unwrap();
    let mut count = 0;
    for entry in fs::read_dir(repo.join("assets")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "cia") {
            continue;
        }
        let name = path.file_stem().unwrap();
        let dir = temp.path().join(name);
        fs::create_dir(&dir).unwrap();
        let cia = fs::read(&path).unwrap();
        let u32at = |o| u32::from_le_bytes(cia[o..o + 4].try_into().unwrap()) as usize;
        let align = |n: usize| (n + 63) & !63;
        let content = align(align(align(align(u32at(0)) + u32at(8)) + u32at(12)) + u32at(16));
        let c = &cia[content..];
        let len = u32::from_le_bytes(c[0x104..0x108].try_into().unwrap()) as usize
            * (512usize << c[0x18e]);
        fs::write(dir.join("base.cxi"), &c[..len]).unwrap();
        let native = |args: &[&str]| {
            let out = std::process::Command::new(&binary)
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{:?}: {}{}",
                name,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };
        native(&[
            "-xtf",
            "cxi",
            "base.cxi",
            "--header",
            "header.bin",
            "--exh",
            "exh.bin",
            "--exefs",
            "exefs.bin",
            "--romfs",
            "romfs.bin",
            "--logo",
            "logo.bin",
            "--plain",
            "plain.bin",
        ]);
        let mut args = vec![
            "-ctf",
            "cxi",
            "native.cxi",
            "--header",
            "header.bin",
            "--exh",
            "exh.bin",
            "--exefs",
            "exefs.bin",
            "--romfs",
            "romfs.bin",
            "--not-encrypt",
        ];
        let mut paths = BTreeMap::from([
            ("header".into(), dir.join("header.bin")),
            ("exh".into(), dir.join("exh.bin")),
            ("exefs".into(), dir.join("exefs.bin")),
            ("romfs".into(), dir.join("romfs.bin")),
        ]);
        for (flag, name, key) in [
            ("--logo", "logo.bin", "logo"),
            ("--plain", "plain.bin", "plain"),
        ] {
            if dir.join(name).exists() {
                args.extend([flag, name]);
                paths.insert(key.into(), dir.join(name));
            }
        }
        native(&args);
        create_ncch(&dir.join("rust.cxi"), &paths).unwrap();
        assert_eq!(
            fs::read(dir.join("native.cxi")).unwrap(),
            fs::read(dir.join("rust.cxi")).unwrap(),
            "{:?}",
            name
        );
        extract_romfs(&dir.join("romfs.bin"), &dir.join("rust-romfs")).unwrap();
        extract_exefs(
            &dir.join("exefs.bin"),
            Some(&dir.join("rust-exefs")),
            None,
            false,
        )
        .unwrap();
        count += 1;
    }
    assert!(count >= 30);
    eprintln!("Compared {count} base CXI files to native 3dstool");
}

#[test]
#[ignore = "Requires locally retained original 3dstool reference binary"]
fn blz_extraction_matches_original_data() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let input = (0..65536)
        .map(|i| ((i / 128) % 17) as u8)
        .collect::<Vec<_>>();
    fs::write(dir.join("raw.bin"), &input).unwrap();
    let out = std::process::Command::new(repo.join("tools/native/3dstool"))
        .current_dir(dir)
        .args([
            "-zvf",
            "raw.bin",
            "--compress-type",
            "blz",
            "--compress-out",
            "compressed.bin",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    fs::create_dir(dir.join("exe")).unwrap();
    fs::copy(dir.join("compressed.bin"), dir.join("exe/code.bin")).unwrap();
    let mut h = vec![0; 512];
    h[..5].copy_from_slice(b".code");
    fs::write(dir.join("h.bin"), h).unwrap();
    create_exefs(&dir.join("exefs.bin"), &dir.join("exe"), &dir.join("h.bin")).unwrap();
    extract_exefs(
        &dir.join("exefs.bin"),
        Some(&dir.join("decoded")),
        None,
        true,
    )
    .unwrap();
    assert_eq!(fs::read(dir.join("decoded/code.bin")).unwrap(), input);
}
