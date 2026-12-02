use nsui::{
    build::{self, Runtime},
    catalog::{self, Layout},
    container,
    project::Project,
};
use std::fs;
use std::path::Path;

fn fixture(platform: &str) -> Vec<u8> {
    match platform {
        "gba" => {
            let mut d = vec![0; 1024 * 1024];
            d[0xa0..0xac].copy_from_slice(b"NSUI RUST   ");
            d[0xb2] = 0x96;
            d[0xbd] = d[0xa0..=0xbc]
                .iter()
                .fold(0u8, |n, b| n.wrapping_sub(*b))
                .wrapping_sub(0x19);
            d
        }
        "nes" => {
            let mut d = vec![0; 16 + 16384 + 8192];
            d[..4].copy_from_slice(b"NES\x1a");
            d[4] = 1;
            d[5] = 1;
            d[16..19].copy_from_slice(&[0x4c, 0, 0x80]);
            for offset in [16 + 0x3ffa, 16 + 0x3ffc, 16 + 0x3ffe] {
                d[offset..offset + 2].copy_from_slice(&0x8000u16.to_le_bytes());
            }
            d
        }
        "gb" | "gbc" => {
            let mut d = vec![0; 32768];
            d[0x100..0x103].copy_from_slice(&[0xc3, 0, 1]);
            d[0x134..0x13d].copy_from_slice(b"NSUI RUST");
            if platform == "gbc" {
                d[0x143] = 0x80;
            }
            d[0x14d] = d[0x134..=0x14c]
                .iter()
                .fold(0u8, |n, b| n.wrapping_sub(*b).wrapping_sub(1));
            d
        }
        _ => vec![0; 32768],
    }
}
#[test]
#[ignore = "Requires locally imported NSUI resources"]
fn native_pipeline_exports_and_detects_corruption() {
    let runtime = Runtime::discover(None).unwrap();
    let all = std::env::var_os("NSUI_TEST_ALL_ENGINES").is_some();
    let temp = tempfile::tempdir().unwrap();
    let mut count = 0;
    for plat in catalog::PLATFORMS {
        for e in plat.engines {
            if !all
                && ![
                    ("gba", "vc"),
                    ("nes", "vc"),
                    ("nes", "fceumm"),
                    ("gb", "vc"),
                    ("snes", "snes9x"),
                    ("nes", "virtuanes"),
                ]
                .contains(&(plat.id, e.id))
            {
                continue;
            }
            let path = temp.path().join(format!("test.{}", plat.extensions[0]));
            fs::write(&path, fixture(plat.id)).unwrap();
            let mut p = Project::from_rom(&path, Some(plat.id)).unwrap();
            p.engine = e.id.into();
            p.short_title = "NSUI Native Test".into();
            p.long_title = p.short_title.clone();
            p.version = [2, 3, 4];
            if let Some(bios) = e.bios {
                let path = temp.path().join(bios);
                fs::write(&path, vec![0; 16384]).unwrap();
                p.bios = Some(path);
            }
            if e.layout == Layout::Retroarch {
                p.core_options
                    .insert("test_option".into(), "enabled".into());
            }
            let output = temp.path().join(format!("{}-{}.cia", plat.id, e.id));
            let mut logs = vec![];
            let report = build::export(&p, &runtime, &output, false, &mut |s| logs.push(s))
                .unwrap_or_else(|err| {
                    panic!("{} / {}: {err:#}\n{}", plat.id, e.id, logs.join("\n"))
                });
            assert!(report.cia.hashes_verified);
            assert_eq!(report.cia.version, [2, 3, 4]);
            let mut bytes = fs::read(&output).unwrap();
            if !all {
                verify_injected_files(&runtime, &p, &bytes, temp.path(), e.layout);
            }
            let index = report.cia.content_offset + 0x400;
            bytes[index] ^= 1;
            assert!(container::parse(&bytes, true).is_err());
            assert!(build::export(&p, &runtime, &output, false, &mut |_| {}).is_err());
            count += 1;
            eprintln!("OK: {} / {}", plat.id, e.id);
        }
    }
    eprintln!(
        "Validated {count} native engine exports; actual console execution remains untested."
    );
    assert_eq!(count, if all { 44 } else { 6 });
}

#[test]
#[ignore = "Requires locally imported NSUI resources"]
fn gba_flash_saves_fit_both_sd_slots() {
    let runtime = Runtime::discover(None).unwrap();
    let temp = tempfile::tempdir().unwrap();
    for (name, signature, override_type, flag, allocation) in [
        ("firered", "FLASH1M_V103", None, 11, 0x40400u64),
        ("rtc", "FLASH1M_V103 SIIRTC_V001", None, 10, 0x40400),
        ("sanyo_override", "SRAM_V110", Some(13), 13, 0x40400),
        ("smaller_override", "FLASH1M_V103", Some(9), 9, 0x30000),
        ("no_save", "", None, 15, 0x30000),
        ("ips_flash", "", None, 11, 0x40400),
    ] {
        let mut data = fixture("gba");
        data[0x200..0x200 + signature.len()].copy_from_slice(signature.as_bytes());
        let path = temp.path().join(format!("{name}.gba"));
        fs::write(&path, &data).unwrap();
        let mut p = Project::from_rom(&path, Some("gba")).unwrap();
        p.gba_save_type = override_type;
        if name == "ips_flash" {
            let patch_path = temp.path().join("save-library.ips");
            fs::write(&patch_path, b"PATCH\x00\x02\x00\x00\x0cFLASH1M_V103EOF").unwrap();
            p.patches.push(patch_path);
        }
        let output = temp.path().join(format!("{name}.cia"));
        let report = build::export(&p, &runtime, &output, false, &mut |_| {}).unwrap();
        let save = report.gba_save.unwrap();
        assert_eq!(save.footer_type, flag);
        assert_eq!(save.sd_save_size, allocation);
        let cia = fs::read(&output).unwrap();
        let ncch = container::first_content(&cia).unwrap();
        let exheader_save_size = u64::from_le_bytes(ncch[0x3c0..0x3c8].try_into().unwrap());
        assert_eq!(
            exheader_save_size, allocation,
            "{name}: exheader allocation"
        );
        // Check the installer metadata independently of the exheader/report.
        let read32 =
            |offset| u32::from_le_bytes(cia[offset..offset + 4].try_into().unwrap()) as usize;
        let align = |n: usize| (n + 63) & !63;
        let ticket = align(align(read32(0)) + read32(8));
        let tmd = align(ticket + read32(12));
        let tmd_save_size = read32(tmd + 0x140 + 0x5a);
        assert_eq!(tmd_save_size as u64, allocation, "{name}: TMD allocation");
        let exefs = u32::from_le_bytes(ncch[0x1a0..0x1a4].try_into().unwrap()) as usize * 512;
        let code_offset =
            u32::from_le_bytes(ncch[exefs + 8..exefs + 12].try_into().unwrap()) as usize;
        let footer = exefs + 512 + code_offset + data.len();
        assert_eq!(ncch[footer + 8], flag, "{name}: selected save chip");
        if (10..=13).contains(&flag) {
            assert!(exheader_save_size >= 2 * (0x200 + 0x20000));
        }
        eprintln!("OK: GBA save allocation / {name}");
    }
}

fn verify_injected_files(_runtime: &Runtime, p: &Project, cia: &[u8], root: &Path, layout: Layout) {
    let ncch = container::first_content(cia).unwrap();
    let original = fs::read(&p.rom).unwrap();
    if layout == Layout::GbaVc {
        let exefs = u32::from_le_bytes(ncch[0x1a0..0x1a4].try_into().unwrap()) as usize * 512;
        let code_offset =
            u32::from_le_bytes(ncch[exefs + 8..exefs + 12].try_into().unwrap()) as usize;
        let code_size =
            u32::from_le_bytes(ncch[exefs + 12..exefs + 16].try_into().unwrap()) as usize;
        let code = &ncch[exefs + 512 + code_offset..exefs + 512 + code_offset + code_size];
        assert_eq!(&code[..original.len()], &original);
        assert_eq!(code.len(), 1024 * 1024 + 864);
        assert_eq!(code[1024 * 1024 + 8], 15);
        return;
    }
    let work = root.join(format!("verify-{}-{}", p.platform, p.engine));
    fs::create_dir(&work).unwrap();
    fs::write(work.join("content.cxi"), ncch).unwrap();
    for args in [
        vec!["-xtf", "cxi", "content.cxi", "--romfs", "romfs.bin"],
        vec!["-xtf", "romfs", "romfs.bin", "--romfs-dir", "romfs"],
    ] {
        let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
        build::helper("3dstool", &args, &work).unwrap();
    }
    let dir = work.join("romfs");
    match layout {
        Layout::NesVc => {
            let rom = fs::read(dir.join("rom/rom.bin")).unwrap();
            assert_eq!(&rom[..4], b"TNES");
            assert_eq!(&rom[16..], &original[16..]);
        }
        Layout::GbVc => assert_eq!(fs::read(dir.join("rom/rom.bin")).unwrap(), original),
        _ => {
            let name = format!("rom.{}", p.rom.extension().unwrap().to_string_lossy());
            assert_eq!(fs::read(dir.join(&name)).unwrap(), original);
            assert_eq!(
                fs::read_to_string(dir.join("rom_path.txt")).unwrap(),
                format!("romfs:/{name}")
            );
            if layout == Layout::Retroarch {
                let cfg = fs::read_to_string(dir.join("retroarch.cfg")).unwrap();
                assert!(cfg.contains("input_player1_a_btn = \"8\""));
                assert!(cfg.contains("nsui_formwarders_data/"));
            } else {
                let cfg = fs::read_to_string(dir.join("rom.cfg")).unwrap();
                assert!(!cfg.contains("=X"));
            }
        }
    }
}
