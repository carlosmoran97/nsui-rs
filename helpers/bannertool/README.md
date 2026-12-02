# Rust bannertool

This crate replaces the bannertool operations used by NSUI with Rust code. The
library and `bannertool` CLI generate the assets themselves; they do not invoke
the original program, a system audio codec, C libraries, or another executable.

The entry point for the application is
`nsui_bannertool::run(args: &[String], working_dir: &Path) -> anyhow::Result<String>`.
Relative paths are resolved against the supplied directory without changing the
process working directory.

## Supported commands

```sh
bannertool makebanner -i banner.png -a sound.wav -o banner.bnr
bannertool makebanner -i banner.png -a sound.ogg -o banner.bnr
bannertool makecwav -i sound.wav -o sound.cwav -l true -s 0 -e 22050
bannertool makesmdh -i icon.png -s "Short title" -l "Long title" -p "Publisher" -o icon.icn
bannertool lz11 -i input.bin -o compressed.bin
bannertool unlz11 -i compressed.bin -o input.bin
```

- `makebanner` converts a 256 × 128 PNG into the original textured CGFX model,
  applies LZ11 compression, and packages its CWAV sound in CBMD/BNR. All 14
  upstream regional PNG and existing-CGFX options are supported. `-ca` accepts
  an existing CWAV instead of decoding audio.
- `makesmdh` creates both Morton-tiled RGB565 icon sizes from a 48 × 48 PNG,
  supports the upstream per-language title/publisher options and metadata fields,
  and writes SMDH. UTF-16 strings are checked against the complete field capacity.
- `makecwav` writes deinterleaved PCM CWAV, including explicit loop points. WAV
  integer PCM 8/16/24/32-bit and IEEE float 32/64-bit inputs are supported, with
  up to eight channels. Samples above 16 bits are converted to 16-bit PCM.
- Ogg/Vorbis is decoded in safe Rust for ordinary mono and stereo streams with
  floor 1, residue 0/1/2, mapping 0, vector codebooks, and channel coupling. Ogg
  checksums and stream continuity are validated; the final granule position
  determines the exact sample count. Floor 0, more than two Vorbis channels,
  multiplexed or chained streams, and seeking are unsupported and return errors.
- `lz11` and `unlz11` provide bounded Nintendo LZ11 encoding and decoding.

PNG is the supported image input format. This is a focused replacement for these
commands, rather than a claim of compatibility with every image/audio format
accepted by the original C dependencies. File, decoded-audio, image, and codebook
limits produce explicit errors. The current inverse MDCT uses a direct Rust
implementation with quadratic complexity; long Vorbis files take more CPU time
than the upstream optimized decoder.

## Source and licensing

Format writers and the CGFX template were translated from the MIT-licensed
[Epicpkmn11/bannertool](https://github.com/Epicpkmn11/bannertool), originally by
[Steveice10](https://github.com/Steveice10/bannertool), using the local source at
commit `51dac927a4c43de769900d91fd3cb6142295263f`. The original notice is in
[LICENSE](LICENSE). The original sources remain useful as a reference; they are
not compiled into this crate.

The Vorbis format algorithms were translated from Sean Barrett and contributors'
`stb_vorbis.c` supplied with that source tree. Its MIT notice is in
[STB-LICENSE.txt](STB-LICENSE.txt). The decoder uses its own safe Rust bit reader,
Huffman tree, packet assembly, transform, and sample conversion. No proprietary
NSUI resource files are included in this crate.

## Verification

From the repository root, the ordinary test suite runs offline and uses only
Rust and the checked-in synthetic fixtures:

```sh
cargo test --offline -p nsui-bannertool
cargo clippy --offline -p nsui-bannertool --all-targets -- -D warnings
```

Optional differential tests can compare a separately available original binary:

```sh
NSUI_BANNERTOOL_REFERENCE=/path/to/original/bannertool \
  cargo test --offline -p nsui-bannertool --test differential -- --include-ignored
```

These compare banners, CWAV, SMDH and LZ11 byte for byte. Five Vorbis fixtures
exercise mono/stereo, 22.05–96 kHz rates, transients, clipping, noise, varying
quality levels, and multiple Ogg pages. Their decoded CWAV headers and sample
counts match the original exactly; observed PCM differences are at most one
16-bit sample unit, from floating-point rounding. The original executable is
used only by these explicitly ignored reference tests.
