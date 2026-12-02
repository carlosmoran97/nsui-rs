# NSUI for Mac — Rust port

**An unofficial Rust port of the original New Super Ultimate Injector for 3DS (NSUI) by Asdolo (Asdolo94), adapted for macOS on Apple Silicon.** Credit for the original tool and its injection workflows belongs to its original author and contributors. This port is independently maintained.

Original project links:

- [NSUI community discussion and beta 27 thread on GBAtemp](https://gbatemp.net/threads/discussion-new-super-ultimate-injector-nsui.500376/).
- [Asdolo's beta 28 debug build announcement](https://gbatemp.net/threads/discussion-new-super-ultimate-injector-nsui.500376/post-9174080).
- [Original NSUI overview, author credits, and release links on GameBrew](https://www.gamebrew.org/wiki/New_Super_Ultimate_Injector_3DS).

The desktop editor, ROM handling, resource importer, and four packaging helpers are implemented in Rust. The app calls the helper libraries directly inside its own process. It does not launch the original Windows EXE or the C/C++ helper executables, and it does not load their OpenSSL libraries.

## Build offline from source

The complete dependency sources are included in `vendor/`. `.cargo/config.toml` replaces crates.io with that local directory and disables network access. An already installed Rust 1.95+ toolchain and the platform's normal linker/SDK are required; on this Mac that means the Apple Silicon Rust target and Xcode command line tools. There is no download, Homebrew, CMake, .NET, ILSpy, or Python step.

```sh
./scripts/build-offline.sh
```

This runs `cargo build --frozen --release --workspace --bins` and builds:

| Output | Source | Purpose |
| --- | --- | --- |
| `target/release/nsui` | `src/` | Desktop app, projects, injection workflow, resource import |
| `target/release/3dstool` | `helpers/3dstool/` | NCCH/CXI/CFA, ExeFS and IVFC RomFS extraction/rebuilding |
| `target/release/makerom` | `helpers/makerom/` | CIA assembly, ticket/TMD, hashes, public test PKI signing |
| `target/release/bannertool` | `helpers/bannertool/` | CGFX/CBMD banners, CWAV sound, SMDH icons, LZ11 |
| `target/release/ctrtool` | `helpers/ctrtool/` | Inspection, extraction and verification of 3DS containers |

`scripts/bootstrap-tools.sh` now **builds these Rust tools from local source** and optionally copies their CLIs into `tools/rust/bin/`. It does not download upstream executables or compile the original C/C++ sources. The app embeds the same Rust libraries and does not need the standalone CLI files beside it.

## Import your existing NSUI resources

Original NSUI base applications, emulator cores, artwork, databases, and BIOS files are data inputs, separate from the Rust source. The public source repository contains resource hashes and the licensed font; it does not redistribute the recovered NSUI payloads or user BIOS/game files.

If your local `assets/` folder is already populated, no import is needed. Otherwise, use your existing local NSUI Windows EXE:

```sh
./scripts/import-nsui.sh '/path/to/Debug/New Super Ultimate Injector for 3DS.exe'
target/release/nsui doctor
```

The importer reads PE and .NET resource structures directly in Rust. It never executes the Windows assembly or deserializes .NET objects. Its output has been checked against all 348 resources previously extracted from the reference EXE, with identical SHA-256 hashes. It performs no download and requires no managed runtime or decompiler.

The 3DS emulator cores contained in those base applications remain the original ARM programs; this work does not rewrite the emulators themselves in Rust. Game execution compatibility still depends on those cores and the selected engine.

## Run and package on macOS

```sh
target/release/nsui
# Or create the standalone app bundle:
./scripts/package-macos.sh
```

Open `dist/NSUI for Mac.app`, choose **Open ROM…**, review the console, method and title, then choose **Export CIA…**. The bundle contains one Rust application executable plus local data resources. It has no C/C++ helper binaries or OpenSSL dylibs. Packaging uses macOS's built-in signing and file utilities; the resulting app is locally ad hoc signed.

Builds and exports run offline. BIOS files are required only for the engines that identify one in the editor. The optional **Show in Finder** action uses macOS's built-in `open` utility; CIA generation does not use it.

## Make a self-contained offline source bundle

```sh
# Source, all four helpers, notices, font and vendored Rust dependencies:
./scripts/make-offline-source.sh
# Private local bundle that also includes your already imported NSUI resources:
./scripts/make-offline-source.sh --with-assets
```

The default output is `offline-source/nsui-rust-source.tar.gz`. A bundle with assets can be transferred locally and built with an empty Cargo cache and network access disabled, without needing the original EXE again. Keep that resource-containing bundle local: those original data inputs are excluded from Git.

## Implemented injection workflows

- 22 console platforms and 44 console/engine choices; `nsui platforms` lists exact identifiers.
- GBA Virtual Console, NES Virtual Console for supported iNES mappers, GB/GBC Virtual Console, Snes9x and VirtuaNES forwarders, and the original bundled RetroArch cores.
- Titles, publisher, title ID, product code, package version, activity flags, screen dimensions, GBA save/color/ghosting settings, RetroArch core options and button mapping.
- PNG/JPEG/BMP artwork, flat banners, banner audio, imported CBMD banners, and bottom screen artwork for forwarders.
- Ordered IPS patches, JSON projects, ROM hashes/header diagnostics, CIA and NCCH hash verification, atomic export and a JSON build report.
- PlayStation CUE tracks beside their CUE file; track references must not contain subdirectories.

Each game needs its own unique ID. New projects derive one in the F0000–FFFFF range from the ROM CRC; review it for collisions with installed titles. Reuse an ID when updating that game. Select the correct GBA EEPROM save type when its signature cannot establish the size. Unsupported NES VC mappers are rejected with another engine suggested.

Version 0.2.1 fixes GBA Virtual Console save persistence for 128 KiB Flash games, including Pokémon FireRed/LeafGreen, Ruby/Sapphire and Emerald. Earlier builds kept the base application's 192 KiB SD save allocation; these games require 257 KiB (`0x40400`) for two save copies and their headers. The export now sets the size from the effective save type, including manual overrides and IPS patches, in both the NCCH exheader and CIA installer metadata. The build report records the selected save type and allocation. This restores the size adjustment in original NSUI's `frmGBAInject.cs`.

Rebuild affected CIAs with the updated app. Save in the game's own menu, then exit through HOME so AGB_FIRM can flush the save to SD ([format documentation](https://docs.mikage.app/3DS_Virtual_Console/#nand-savegame)). Existing installations may retain an undersized save file; back up any available save before removing or reinstalling a title. A new build cannot recover progress already lost on the console.

Exports require a 3DS with custom firmware, as with the original NSUI. Output is unencrypted and uses public test signatures, not Nintendo production signatures. Input limits are 512 MiB for ROMs and 32 MiB for GBA. Hash verification does not establish physical-console compatibility; hardware testing remains necessary.

## Scope of the Rust helper ports

The four helpers implement this application's unencrypted build/inspection workflow. They do not claim every command offered by the much broader upstream tools. Encryption and external keys, ELF/RSF compilation, CCI/system-firmware handling, and unrelated patch/remap/model commands are unsupported where documented. Unknown or unsupported operations produce an error; they never fall back to an external executable. Each crate's README lists its exact format and CLI coverage.

Original Windows `.nsi` imports, SNES/Game Gear/PC Engine **Virtual Console** methods, NES Download Play, custom GBA sleep/reset patches, 3D banner model editing, original VC palette/button editors, online artwork lookup, video/website injection, and network installation remain outside the initial application port. Supported emulator alternatives are available for those console games where listed.

## Command line

```sh
target/release/nsui inspect /path/to/game.gba
target/release/nsui new /path/to/game.gba --output game.nsui.json
target/release/nsui build game.nsui.json --output game.cia
target/release/nsui verify game.cia
target/release/nsui gui game.nsui.json
target/release/ctrtool --help
```

`build` preserves existing output unless `--overwrite` is supplied. JSON input paths resolve relative to their project file. `--resources` or `NSUI_RESOURCE_DIR` selects a directory containing `assets/`.

## Verify the source and format translations

```sh
# Generated-data tests need no original resources, external helpers or network:
cargo test --frozen --workspace
cargo clippy --frozen --workspace --all-targets -- -D warnings
# Requires only your local imported data, using the Rust implementations:
cargo test --frozen --package nsui --test pipeline -- --ignored --nocapture
NSUI_TEST_ALL_ENGINES=1 cargo test --frozen --package nsui --test pipeline -- --ignored --nocapture
```

Optional ignored differential tests in the helper crates compare against locally retained C/C++ reference executables. Those executables are test oracles only: the ordinary build, tests, app and Rust helper CLIs do not require them. Rust 3dstool rebuilding was compared byte-for-byte across all 38 supplied base CXIs; makerom's signed TMD/metadata and bannertool's generated assets are also compared to upstream output.

## Provenance and notices

The format translations use the locally retained, MIT-licensed sources from [3dstool](https://github.com/dnasdw/3dstool), [Project_CTR](https://github.com/3DSGuy/Project_CTR) and [bannertool](https://github.com/Epicpkmn11/bannertool). Their notices are retained in each helper crate and in `notices/`; vendored dependencies retain their own licenses. Original NSUI attribution and resource fingerprints are in `reverse-engineering/`. The earlier C# decompilation remains excluded local reference material; it is not a build dependency.
