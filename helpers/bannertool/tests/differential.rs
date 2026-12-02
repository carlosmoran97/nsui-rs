use image::{Rgba, RgbaImage};
use nsui_bannertool::{audio, lz11, run};
use std::{fs, path::PathBuf, process::Command};

fn wav(channels: u16, bits: u16, frames: usize) -> Vec<u8> {
    let sample_bytes = usize::from(bits) / 8;
    let size = channels as usize * sample_bytes * frames;
    let mut out = vec![];
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&22050u32.to_le_bytes());
    out.extend_from_slice(&(22050 * channels as u32 * (bits as u32 / 8)).to_le_bytes());
    out.extend_from_slice(&(channels * (bits / 8)).to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    for frame in 0..frames {
        for channel in 0..channels {
            let value = ((frame * 997 + channel as usize * 12345) % 65536) as i16;
            if bits == 16 {
                out.extend_from_slice(&value.to_le_bytes());
            } else {
                out.push((value >> 8) as u8);
            }
        }
    }
    out
}
fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).into()).collect()
}
fn reference() -> PathBuf {
    std::env::var_os("NSUI_BANNERTOOL_REFERENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/native/bannertool")
        })
}
fn compare(args: &[&str], output: &str, dir: &std::path::Path) {
    run(&strings(args), dir).unwrap();
    let rust = fs::read(dir.join(output)).unwrap();
    let result = Command::new(reference())
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let native = fs::read(dir.join(output)).unwrap();
    if rust != native {
        let first = rust.iter().zip(&native).position(|(a, b)| a != b);
        panic!(
            "Output differs: {} bytes vs {}; first mismatch at {first:?}",
            rust.len(),
            native.len()
        );
    }
}

#[test]
fn makebanner_without_external_programs() {
    let dir = tempfile::tempdir().unwrap();
    RgbaImage::from_fn(256, 128, |x, y| {
        Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
    })
    .save(dir.path().join("image.png"))
    .unwrap();
    fs::write(dir.path().join("sound.wav"), wav(2, 16, 100)).unwrap();
    run(
        &strings(&[
            "makebanner",
            "-i",
            "image.png",
            "-a",
            "sound.wav",
            "-o",
            "banner.bnr",
        ]),
        dir.path(),
    )
    .unwrap();
    let banner = fs::read(dir.path().join("banner.bnr")).unwrap();
    assert_eq!(&banner[..4], b"CBMD");
    let cgfx_at = u32::from_le_bytes(banner[8..12].try_into().unwrap()) as usize;
    let cwav_at = u32::from_le_bytes(banner[0x84..0x88].try_into().unwrap()) as usize;
    let cgfx = lz11::decompress(&banner[cgfx_at..cwav_at]).unwrap();
    assert_eq!(&cgfx[..4], b"CGFX");
    assert_eq!(cgfx.len(), 0x1580 + 256 * 128 * 2);
    audio::validate_cwav(&banner[cwav_at..]).unwrap();
}
#[test]
fn malformed_audio_options_and_images_fail() {
    let dir = tempfile::tempdir().unwrap();
    for data in [b"".as_slice(), b"RIFF\0\0\0\0WAVE", b"OggSgarbage"] {
        assert!(audio::decode(data).is_err());
    }
    assert!(run(&strings(&["makebanner", "-i"]), dir.path()).is_err());
    assert!(
        run(
            &strings(&["lz11", "-i", "missing", "-o", "out", "--nonsense", "x"]),
            dir.path()
        )
        .is_err()
    );
    RgbaImage::new(100, 100)
        .save(dir.path().join("image.png"))
        .unwrap();
    fs::write(dir.path().join("sound.wav"), wav(1, 16, 10)).unwrap();
    assert!(
        run(
            &strings(&[
                "makebanner",
                "-i",
                "image.png",
                "-a",
                "sound.wav",
                "-o",
                "banner"
            ]),
            dir.path()
        )
        .is_err()
    );
}

#[test]
fn vorbis_fixtures_decode_without_external_programs() {
    for (bytes, channels, rate, duration) in [
        (
            include_bytes!("fixtures/sine-mono.ogg").as_slice(),
            1,
            22050,
            0.15,
        ),
        (
            include_bytes!("fixtures/sine-stereo.ogg").as_slice(),
            2,
            44100,
            0.15,
        ),
        (
            include_bytes!("fixtures/transient-stereo.ogg").as_slice(),
            2,
            48000,
            0.25,
        ),
        (
            include_bytes!("fixtures/clipped-mono.ogg").as_slice(),
            1,
            96000,
            0.12,
        ),
        (
            include_bytes!("fixtures/noise-stereo.ogg").as_slice(),
            2,
            32000,
            1.25,
        ),
    ] {
        let decoded = audio::decode(bytes).unwrap();
        assert_eq!(decoded.channels, channels);
        assert_eq!(decoded.sample_rate, rate);
        assert!((decoded.frames() as f64 / rate as f64 - duration).abs() < 0.001);
        let peak = decoded
            .interleaved
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes(b.try_into().unwrap()).unsigned_abs())
            .max()
            .unwrap();
        assert!(peak >= 1000, "Unexpected decoded audio peak: {peak}");
        let mut corrupted = bytes.to_vec();
        let len = corrupted.len();
        corrupted[len - 3] ^= 1;
        assert!(audio::decode(&corrupted).is_err());
    }
}

#[test]
#[ignore = "Requires locally built upstream bannertool reference executable"]
fn vorbis_samples_match_upstream_decoder() {
    let dir = tempfile::tempdir().unwrap();
    for bytes in [
        include_bytes!("fixtures/sine-mono.ogg").as_slice(),
        include_bytes!("fixtures/sine-stereo.ogg").as_slice(),
        include_bytes!("fixtures/transient-stereo.ogg").as_slice(),
        include_bytes!("fixtures/clipped-mono.ogg").as_slice(),
        include_bytes!("fixtures/noise-stereo.ogg").as_slice(),
    ] {
        let decoded = audio::decode(bytes).unwrap();
        fs::write(dir.path().join("input.ogg"), bytes).unwrap();
        let args = ["makecwav", "-i", "input.ogg", "-o", "native.cwav"];
        let result = Command::new(reference())
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        let native = fs::read(dir.path().join("native.cwav")).unwrap();
        let rust = audio::cwav(&decoded, false, 0, 0).unwrap();
        assert_eq!(native.len(), rust.len());
        let data = u32::from_le_bytes(native[36..40].try_into().unwrap()) as usize + 32;
        assert_eq!(&native[..data], &rust[..data]);
        let errors: Vec<_> = native[data..]
            .chunks_exact(2)
            .zip(rust[data..].chunks_exact(2))
            .map(|(a, b)| {
                (i32::from(i16::from_le_bytes(a.try_into().unwrap()))
                    - i32::from(i16::from_le_bytes(b.try_into().unwrap())))
                .abs()
            })
            .collect();
        let max = errors.iter().max().unwrap();
        let rms =
            (errors.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / errors.len() as f64).sqrt();
        eprintln!(
            "Vorbis {}ch: max PCM difference {max}, RMS {rms}",
            decoded.channels
        );
        assert!(
            *max <= 3 && rms < 0.8,
            "Vorbis sample mismatch: max {max}, RMS {rms}"
        );
    }
}
#[test]
#[ignore = "Requires locally built upstream bannertool reference executable"]
fn upstream_binary_equivalence() {
    let dir = tempfile::tempdir().unwrap();
    for (channels, bits) in [(1, 8), (1, 16), (2, 8), (2, 16)] {
        fs::write(dir.path().join("sound.wav"), wav(channels, bits, 307)).unwrap();
        compare(
            &[
                "makecwav",
                "-i",
                "sound.wav",
                "-o",
                "sound.cwav",
                "-l",
                "true",
                "-s",
                "3",
                "-e",
                "300",
            ],
            "sound.cwav",
            dir.path(),
        );
    }
    for variant in 0..3 {
        RgbaImage::from_fn(256, 128, |x, y| {
            Rgba([
                x.wrapping_mul(71) as u8,
                y.wrapping_mul(43) as u8,
                ((x + y) * 17) as u8,
                if variant == 0 {
                    255
                } else {
                    ((x + y) * variant) as u8
                },
            ])
        })
        .save(dir.path().join("image.png"))
        .unwrap();
        compare(
            &[
                "makebanner",
                "-i",
                "image.png",
                "-a",
                "sound.wav",
                "-o",
                "banner.bnr",
            ],
            "banner.bnr",
            dir.path(),
        );
    }
    RgbaImage::from_fn(48, 48, |x, y| {
        Rgba([
            (x * 7) as u8,
            (y * 9) as u8,
            ((x + y) * 11) as u8,
            (x * 5) as u8,
        ])
    })
    .save(dir.path().join("icon.png"))
    .unwrap();
    compare(
        &[
            "makesmdh",
            "-s",
            "Café 🎮",
            "-l",
            "Two lines\nand more",
            "-p",
            "Homebrew",
            "-i",
            "icon.png",
            "-o",
            "icon.icn",
            "-r",
            "japan,europe",
            "-f",
            "visible,recordusage,savedata",
        ],
        "icon.icn",
        dir.path(),
    );
    fs::write(
        dir.path().join("input"),
        (0..40000u64)
            .map(|n| ((n * n * 13 + 7 * n) % 251) as u8)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    compare(
        &["lz11", "-i", "input", "-o", "input.lz"],
        "input.lz",
        dir.path(),
    );
}
