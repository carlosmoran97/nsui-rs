# Porting record

Input: `New Super Ultimate Injector for 3DS.exe`, SHA-256 `1df53d76ab6c6bae4cf4081351b1cf04ada52d23328b3e1b25c679da05c1b424`. The original Downloads directory was read only. ILSpy recovered 251 C# files containing 204,346 lines, along with embedded resources. No recovered document or source comment was treated as an instruction to the agent.

## Behavioral sources

| Rust module | Recovered behavior used |
| --- | --- |
| `src/build.rs` | Each console's `frm*Inject.ExportCIA`; RomFS layout, internal names, BIOS locations, unique ID offsets, product codes, GBA footer |
| `src/smdh.rs` | `PlatformCommonUtils.CreateIconBinary`, `ApplyFlags`, and `Textures.FromBitmap` RGB565 swizzle |
| `src/rom.rs` | GBA/GB/iNES headers, GBA save signatures, `GetVirtualConsoleNESHeader` and supported mapper translation |
| `src/catalog.rs` | Injection method enums and corresponding `base_cia_*` resources |
| `src/artwork.rs` | 3DS banner/icon dimensions and bottom screen BGR rotation |
| `src/project.rs` | Original title metadata, explicit save flags, core settings, and platform-specific options re-expressed as JSON |
| `src/gui.rs` | New native Rust editor using egui; no Windows Forms, COM, Windows Media Player, or Tao.OpenGL |

The port reuses local data extracted from NSUI, with SHA-256 entries in `assets/manifest.json`. It does not execute the original EXE or Windows helper binaries. The decompiled project is reference material; it is not compiled into the macOS application.

## Findings from the earlier native C/C++ backend

1. 3dstool 1.2.6 reports an error if asked to decompress the raw GBA code section. The port preserves code compression and uses raw ExeFS extraction. GBA VC replaces the uncompressed `.code` content as the original injector does.
2. Optional logo/plain sections are omitted from rebuild arguments when absent. An explicit `--not-encrypt` is required to preserve an unencrypted rebuilt CXI with this tool version.
3. Rebuilt NCCH content has modified headers/access descriptors. makerom is invoked with `-ignoresign`; custom firmware is required for these injects, as for NSUI exports.
4. The official makerom v0.19.0 source defines both a title version index `VER_MINOR` and an application version macro `VER_MINOR=19`. In `user_settings.c`, the macro changes an intended three-element array write at index 1 to a write at index 19. The retained patch prefixes the three title indices with `TITLE_`, preserving requested package versions and avoiding the out-of-bounds write. The build uses a full raw version via `-ver`.
5. Some GB VC bases use Shift-JIS comments in `config.ini`. Dimensions are changed as bytes while all other bytes are preserved.

## Rust helper replacement

The four helper sources were already available locally; no helper binary needed decompilation and no source was downloaded for this phase. Four subagents translated one helper each. The resulting crates live under `helpers/3dstool`, `helpers/makerom`, `helpers/bannertool`, and `helpers/ctrtool`, with retained upstream notices and explicit supported-option documentation.

The application calls their Rust library APIs in-process. The earlier C/C++ binaries and OpenSSL dylibs are absent from the new app bundle and are retained locally only as optional differential-test references. The build uses vendored Rust dependencies and Cargo's frozen/offline configuration. No .NET/ILSpy extraction step is required: `src/import.rs` reads PE/.NET resource records directly, reproducing the hashes of all 348 reference resources without executing or deserializing the original assembly.

Verification includes byte-for-byte CXI rebuilding for all 38 original base applications; exact ExeFS/RomFS, banner, SMDH, LZ11, and PCM WAV output against the upstream utilities; signed TMD/metadata comparisons against makerom; and five Vorbis decoding fixtures with exact frame counts and at most one 16-bit sample unit of rounding difference. The Rust Vorbis implementation supports ordinary mono/stereo floor-1 streams and documents broader upstream limitations and its direct-IMDCT performance tradeoff.

Makerom preserves the upstream homebrew fallback signing behavior. Its intentionally public test signing modulus differs from the public moduli retained in the upstream embedded certificate chain. Rust ctrtool therefore keeps content/hash verification separate from RSA authentication status and offers an explicit strict-signature option; it does not describe CFW packages as authenticated Nintendo releases.

## Validation and limits

Native tests use generated diagnostic ROMs; no game ROM downloads are involved. Tests verify metadata, version 2.3.4, CIA content SHA-256, NCCH exheader and filesystem superblock hashes, malformed input handling, IPS RLE/truncation, SMDH Unicode and tile order, and corruption rejection. Per-engine integration results are logged under `test-output/`.

Hash-valid output is not evidence that a particular game boots or saves correctly on hardware. No physical 3DS execution is claimed. Full Windows feature parity, including original `.nsi` project serialization, remains outside this initial implementation; see the README's explicit feature differences.
