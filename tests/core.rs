use image::{Rgb, RgbImage};
use nsui::{container, patch, project::Project, rom, smdh};

#[test]
fn smdh_has_unicode_titles_flags_and_morton_pixels() {
    let p = Project {
        short_title: "Café 🎮".into(),
        long_title: "First\nSecond".into(),
        publisher: "Homebrew".into(),
        auto_save: true,
        ..Project::default()
    };
    let mut template = vec![0; 0x36c0];
    template[..4].copy_from_slice(b"SMDH");
    let img = RgbImage::from_pixel(48, 48, Rgb([255, 0, 0]));
    let data = smdh::create(&p, &template, &img, true).unwrap();
    let text: Vec<u8> = p
        .short_title
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for lang in 0..16 {
        assert_eq!(&data[8 + lang * 512..8 + lang * 512 + text.len()], text);
    }
    assert_eq!(
        u32::from_le_bytes(data[0x2028..0x202c].try_into().unwrap()),
        0x595
    );
    assert_eq!(&data[0x2040..0x2044], b"\0\xf8\0\xf8");
    let pattern = RgbImage::from_fn(8, 8, |x, y| Rgb([(x * 32) as u8, (y * 32) as u8, 0]));
    let b = smdh::rgb565(&pattern);
    assert_eq!(u16::from_le_bytes(b[2..4].try_into().unwrap()), 0x2000); // (1,0)
    assert_eq!(u16::from_le_bytes(b[4..6].try_into().unwrap()), 0x0100); // (0,1)
}
#[test]
fn ines_conversion_preserves_program_data() {
    let mut input = vec![0; 16 + 16384 + 8192];
    input[..4].copy_from_slice(b"NES\x1a");
    input[4] = 1;
    input[5] = 1;
    input[6] = 1;
    input[16..].fill(0xa5);
    let out = rom::nes_vc(&input).unwrap();
    assert_eq!(&out[..10], b"TNES\0\x02\x01\0\x02\0");
    assert_eq!(&out[16..], &input[16..]);
    input[7] = 0x80;
    assert!(rom::nes_vc(&input).is_err());
    input[7] = 0;
    input[6] |= 4;
    assert!(rom::nes_vc(&input).is_err());
}
#[test]
fn truncated_containers_and_patches_do_not_panic() {
    for size in 0..2048 {
        let bytes = vec![0xff; size];
        assert!(container::parse(&bytes, true).is_err());
        assert!(patch::apply_ips(b"rom", &bytes, 1024).is_err());
    }
}
#[test]
fn save_detection_handles_rtc_and_ambiguous_eeprom() {
    assert_eq!(rom::gba_save_flag(b"FLASH1M_V103 SIIRTC_V001").unwrap(), 10);
    assert_eq!(rom::gba_save_flag(b"FLASH1M_V103").unwrap(), 11);
    assert_eq!(rom::gba_save_flag(b"SRAM_V110").unwrap(), 14);
    assert!(rom::gba_save_flag(b"EEPROM_V124").is_err());
}
#[test]
fn project_relative_inputs_resolve_against_project_directory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("project.json");
    let p = Project {
        rom: "game.gba".into(),
        icon: Some("art.png".into()),
        patches: vec!["fix.ips".into()],
        ..Project::default()
    };
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(
        loaded.rom,
        std::fs::canonicalize(temp.path()).unwrap().join("game.gba")
    );
    assert_eq!(
        loaded.patches[0],
        std::fs::canonicalize(temp.path()).unwrap().join("fix.ips")
    );
}
