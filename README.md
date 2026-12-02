# NSUI for Mac — Rust port

**This project is an unofficial Rust port of the original New Super Ultimate Injector for 3DS (NSUI) by Asdolo (Asdolo94), adapted for macOS on Apple Silicon.** Credit for the original NSUI tool and its injection workflows belongs to its original author and contributors. This port is independently maintained.

Original project links:

- [NSUI community discussion and beta 27 thread on GBAtemp](https://gbatemp.net/threads/discussion-new-super-ultimate-injector-nsui.500376/).
- [Asdolo's NSUI beta 28 debug build announcement](https://gbatemp.net/threads/discussion-new-super-ultimate-injector-nsui.500376/post-9174080).
- [Original NSUI overview, author credits, and release links on GameBrew](https://www.gamebrew.org/wiki/New_Super_Ultimate_Injector_3DS).

The editor, project format, ROM inspection, IPS patching, SMDH creation, artwork processing, injection orchestration, and CIA validation are implemented in Rust. Native ARM64 builds of 3dstool, makerom, ctrtool, and bannertool handle the established 3DS binary formats. The initial reconstruction used a local copy of **New Super Ultimate Injector for 3DS.exe** as a behavioral reference.

## What this repository contains

The public repository contains the Rust source, tests, setup and packaging scripts, upstream tool patch, third-party notices, and resource hashes. The original Windows EXE, recovered NSUI resources and base CIAs, decompiled C#, native tool binaries, generated CIA files, and built app bundle are local inputs or generated outputs. Import resources from your own local NSUI copy and build the host tools before running the injector.

## Set up from a fresh clone

Requirements: an Apple Silicon Mac, a current Rust toolchain with edition 2024 support, Python 3, the .NET 8 SDK for the one-time import, Xcode command line tools, CMake, Homebrew, and OpenSSL 3. The .NET SDK is available from [Microsoft's official download page](https://dotnet.microsoft.com/en-us/download/dotnet/8.0).

```sh
git clone https://github.com/carlosmoran97/nsui-rs.git
cd nsui-rs
cargo fetch --locked
./scripts/import-nsui.sh '/path/to/Debug/New Super Ultimate Injector for 3DS.exe'
./scripts/bootstrap-tools.sh
cargo run --locked --offline -- doctor
./scripts/package-macos.sh
```

The import step uses [ILSpyCmd](https://github.com/icsharpcode/ILSpy) to read the local EXE and extract its embedded data. It does not run the Windows application. NSUI distributions may contain different resource versions; the reference build's hashes are recorded in `reverse-engineering/provenance.json` and `assets/manifest.json`.

## Run on this Mac

After setup and packaging, open `dist/NSUI for Mac.app`. Choose **Open ROM…**, review the console, injection method and game title, then choose **Export CIA…**. The app works offline. Additional BIOS files are required only for the engines that identify one in the editor.

The app bundle contains its own data and host tools. It does not need .NET, Windows, Wine, Homebrew, or Rust installed to run. This build is for macOS on Apple Silicon and is locally ad hoc signed.

## Implemented workflows

- 22 console platforms and 44 console/engine choices. Run `nsui platforms` for exact identifiers.
- GBA Virtual Console, NES Virtual Console for supported iNES mappers, GB/GBC Virtual Console, Snes9x and VirtuaNES forwarders, plus the bundled RetroArch cores.
- Editable titles, publisher, unique title ID, product code, version, activity flags, screen dimensions, GBA save type/color/ghosting, and RetroArch options and button mapping.
- PNG/JPEG/BMP icons and flat banners, WAV/OGG banner audio, imported CBMD banner binaries, and bottom screen artwork for forwarders.
- Ordered IPS patches, JSON projects, ROM hashes and header diagnostics, CIA content and NCCH hash verification, atomic CIA export, and a JSON build report beside each exported CIA.
- PlayStation CUE tracks can be copied from the same folder as their CUE file. Track filenames must not contain subdirectories.

Each game needs its own unique ID. A new project starts with an ID derived from the ROM CRC in the F0000–FFFFF range; review it for collisions with your installed titles. Reuse an ID only when updating that game.

For GBA EEPROM games, select the correct save size if detection cannot determine it. The save selector includes all original footer flags. A ROM signature alone cannot reliably distinguish 512-byte EEPROM from 8-KiB EEPROM. Unsupported NES VC mappers are rejected with an alternative engine suggested.

## Differences from the Windows application

This is a functional initial port, not full NSUI feature parity. Windows `.nsi` projects are not imported; save new projects as `.nsui.json`. SNES/Game Gear/PC Engine **Virtual Console** injection, NES Download Play, the custom GBA sleep/reset patches, 3D banner model editing, original VC button/palette editors, online artwork lookup, video/website injection, and network installation are not implemented. Those console games can use the listed emulator engines where applicable.

The bundled emulator cores are the versions recovered from the supplied NSUI, not current upstream emulator releases. Export verification checks container structure and hashes; it does not establish game compatibility or successful execution on a physical 3DS. Hardware testing is still required.

Exports are intended for a 3DS with custom firmware, as with the original NSUI. They are unencrypted and do not carry Nintendo signatures. ROM inputs are limited to 512 MiB (32 MiB for GBA).

## Command line

```sh
cargo run --locked --offline -- doctor
cargo run --locked --offline -- inspect /path/to/game.gba
cargo run --locked --offline -- new /path/to/game.gba --output game.nsui.json
cargo run --locked --offline -- build game.nsui.json --output game.cia
cargo run --locked --offline -- verify game.cia
cargo run --locked --offline -- gui game.nsui.json
```

`build` preserves existing output files unless `--overwrite` is supplied. JSON projects may reference relative files; they resolve against the project file's directory. `--resources /path/to/root` or `NSUI_RESOURCE_DIR` can select an alternate directory containing `assets/` and `tools/native/`.

## Build and verify

```sh
cargo test --locked --offline
# Requires locally imported resources and built host tools:
cargo test --locked --offline --test pipeline -- --ignored --nocapture
NSUI_TEST_ALL_ENGINES=1 cargo test --locked --offline --test pipeline -- --ignored --nocapture
./scripts/package-macos.sh
```

The default test suite runs without recovered resources. Native pipeline tests are explicitly ignored by default because they need local NSUI data and host tools. The full pipeline test builds diagnostic inputs through every listed engine, checks the resulting IDs, versions and hashes, and confirms that corrupted output fails verification. These generated inputs are structural test fixtures and are not proof of hardware compatibility.

To recreate host tools, install Xcode command line tools, CMake, and OpenSSL 3, then run `scripts/bootstrap-tools.sh`. It uses pinned upstream commits/releases and places OpenSSL libraries beside 3dstool with relative loader paths.

The bundled makerom is built from v0.19.0 with `tools/patches/makerom-title-version.patch`. That patch gives the title version indices distinct names so the application's `VER_MINOR` macro cannot redirect a title's minor version write into index 19 of a three-element array. Version 2.3.4 is covered by every engine's export test.

## Decompilation and provenance

After importing, `reverse-engineering/decompiled/` contains locally recovered C# and RESX files from [ILSpy](https://github.com/icsharpcode/ILSpy). This generated directory is excluded from Git. Original input hashes and tool provenance are recorded in `reverse-engineering/provenance.json`; extracted data hashes are in `assets/manifest.json`.

To repeat the local import:

```sh
./scripts/import-nsui.sh '/path/to/Debug/New Super Ultimate Injector for 3DS.exe'
```

The extractor only reads XML and decodes data. It does not execute the original application or deserialize embedded .NET objects. The source EXE is unchanged.

Third-party host tools: [Project_CTR](https://github.com/3DSGuy/Project_CTR), [3dstool](https://github.com/dnasdw/3dstool), and [bannertool](https://github.com/Epicpkmn11/bannertool). Their notices and bundled library/font notices are retained in `notices/` and `assets/fonts/`. Original NSUI data and derived C# remain local reference material with their original ownership; this project does not grant redistribution rights to those resources.
