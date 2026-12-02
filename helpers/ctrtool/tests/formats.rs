use nsui_ctrtool::{inspect_cia, inspect_exefs, inspect_ncch, inspect_ticket, inspect_tmd, run};
use nsui_makerom::{BuildOptions, Content, build_cia};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

fn cfa() -> Vec<u8> {
    let mut data = vec![0; 0x200];
    data[0x100..0x104].copy_from_slice(b"NCCH");
    data[0x104..0x108].copy_from_slice(&1u32.to_le_bytes());
    for off in [0x108, 0x118] {
        data[off..off + 8].copy_from_slice(&0x0004_0000_0f12_3400u64.to_le_bytes());
    }
    data[0x150..0x154].copy_from_slice(b"TEST");
    data[0x18d] = 1;
    data[0x18f] = 4;
    data
}
fn cia() -> Vec<u8> {
    build_cia(
        &[Content {
            index: 0,
            id: 0x12345678,
            data: cfa(),
            optional: false,
        }],
        &BuildOptions {
            version: Some((2 << 10) | (3 << 4) | 4),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn verifies_signed_cia_and_extracted_metadata() {
    let data = cia();
    let info = inspect_cia(&data, true).unwrap();
    assert_eq!(info.title_id, 0x0004_0000_0f12_3400);
    assert_eq!(info.version, (2 << 10) | (3 << 4) | 4);
    assert_eq!(
        &data[info.contents[0].offset..info.contents[0].offset + info.contents[0].size],
        &cfa()
    );
    let tmd = inspect_tmd(&data[info.tmd.0..info.tmd.0 + info.tmd.1], true).unwrap();
    let ticket = inspect_ticket(&data[info.ticket.0..info.ticket.0 + info.ticket.1]).unwrap();
    assert_eq!(tmd.title_id, ticket.title_id);
    assert_eq!(tmd.records[0].id, 0x12345678);
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("game.cia"), &data).unwrap();
    let text = run(
        &[
            "--verify",
            "--contents=out/content",
            "--tik=ticket.bin",
            "--tmd=tmd.bin",
            "game.cia",
        ]
        .map(String::from),
        root.path(),
    )
    .unwrap();
    assert!(text.contains("2.3.4"));
    assert!(text.contains("content/TMD hashes: GOOD"));
    assert!(text.contains("Signature Ticket: FAIL"));
    assert!(
        run(
            &["--strict-signatures", "game.cia"].map(String::from),
            root.path()
        )
        .is_err()
    );
    assert_eq!(
        fs::read(root.path().join("out/content.0000.12345678")).unwrap(),
        cfa()
    );
    assert_eq!(
        inspect_ticket(&fs::read(root.path().join("ticket.bin")).unwrap())
            .unwrap()
            .version,
        (2 << 10) | (3 << 4) | 4
    );
}

#[test]
fn detects_content_tmd_and_signature_corruption() {
    let data = cia();
    let info = inspect_cia(&data, false).unwrap();
    let mut bad = data.clone();
    bad[info.contents[0].offset + 0x150] ^= 1;
    assert!(
        inspect_cia(&bad, true)
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    let mut bad = data.clone();
    bad[info.tmd.0 + 0x140 + 0xc4 + 4] ^= 1;
    assert!(inspect_cia(&bad, true).is_err());
    let mut bad = data.clone();
    bad[info.ticket.0 + 4] ^= 1;
    assert!(!inspect_cia(&bad, true).unwrap().signatures[0].valid);
    let mut bad = data.clone();
    bad[info.tmd.0 + 0x140 + 0x9c] ^= 1;
    assert!(inspect_cia(&bad, false).is_err());
}

#[test]
fn filesystems_extract_without_external_executables() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("files");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("hello.txt"), b"hello Rust").unwrap();
    nsui_3dstool::create_romfs(&root.path().join("romfs.bin"), &input).unwrap();
    run(
        &[
            "-t",
            "romfs",
            "--verify",
            "--listromfs",
            "--romfsdir=out-romfs",
            "romfs.bin",
        ]
        .map(String::from),
        root.path(),
    )
    .unwrap();
    assert_eq!(
        fs::read(root.path().join("out-romfs/hello.txt")).unwrap(),
        b"hello Rust"
    );
    let mut exefs = vec![0; 0x400];
    exefs[..4].copy_from_slice(b"icon");
    exefs[12..16].copy_from_slice(&4u32.to_le_bytes());
    exefs[0x200..0x204].copy_from_slice(b"SMDH");
    exefs[0x1e0..0x200].copy_from_slice(&Sha256::digest(b"SMDH"));
    assert_eq!(inspect_exefs(&exefs, true).unwrap()[0].name, "icon");
    fs::write(root.path().join("exefs.bin"), exefs).unwrap();
    run(
        &[
            "-t",
            "exefs",
            "--verify",
            "--exefsdir=out-exefs",
            "exefs.bin",
        ]
        .map(String::from),
        root.path(),
    )
    .unwrap();
    assert_eq!(
        fs::read(root.path().join("out-exefs/icon.bin")).unwrap(),
        b"SMDH"
    );
}

#[test]
fn rejects_malformed_and_path_escape_inputs() {
    for size in 0..4096 {
        let data = vec![0xff; size];
        assert!(inspect_cia(&data, true).is_err());
        assert!(inspect_tmd(&data, true).is_err());
        assert!(inspect_ticket(&data).is_err());
        assert!(inspect_ncch(&data, true).is_err());
        assert!(inspect_exefs(&data, true).is_err());
    }
    let mut bad = vec![0; 0x200];
    bad[..4].copy_from_slice(b"../x");
    assert!(inspect_exefs(&bad, false).is_err());
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("game.cia"), cia()).unwrap();
    assert!(
        run(
            &["--tik=game.cia", "game.cia"].map(String::from),
            root.path()
        )
        .is_err()
    );
    assert!(
        run(
            &["--titlekey=deadbeef", "game.cia"].map(String::from),
            root.path()
        )
        .is_err()
    );
}

#[test]
#[ignore = "Requires locally retained original native ctrtool and private NSUI templates"]
fn differential_content_extraction_matches_native() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let native = project.join("tools/native/ctrtool");
    assert!(native.is_file());
    let root = tempfile::tempdir().unwrap();
    let bytes = cia();
    fs::write(root.path().join("built.cia"), &bytes).unwrap();
    let native_out = std::process::Command::new(&native)
        .current_dir(root.path())
        .args(["--contents=native", "built.cia"])
        .output()
        .unwrap();
    assert!(
        native_out.status.success(),
        "{}",
        String::from_utf8_lossy(&native_out.stderr)
    );
    run(
        &["--contents=rust", "--verify", "built.cia"].map(String::from),
        root.path(),
    )
    .unwrap();
    assert_eq!(
        fs::read(root.path().join("rust.0000.12345678")).unwrap(),
        fs::read(root.path().join("native.0000.12345678")).unwrap()
    );
    let mut count = 0;
    for file in fs::read_dir(project.join("assets")).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_none_or(|e| e != "cia") {
            continue;
        }
        let bytes = fs::read(&file).unwrap();
        let info = inspect_cia(&bytes, false).unwrap();
        assert!(!info.contents.is_empty());
        for c in info.contents {
            inspect_ncch(&bytes[c.offset..c.offset + c.size], true).unwrap();
        }
        count += 1;
    }
    assert_eq!(count, 38);
    // Native and Rust both parse all extracted public test certificate sections.
    let info = inspect_cia(&bytes, true).unwrap();
    let mut paths = BTreeMap::new();
    paths.insert("header".into(), root.path().join("header.bin"));
    fs::write(
        root.path().join("content.cfa"),
        &bytes[info.contents[0].offset..info.contents[0].offset + info.contents[0].size],
    )
    .unwrap();
    nsui_3dstool::extract_ncch(&root.path().join("content.cfa"), &paths).unwrap();
}
