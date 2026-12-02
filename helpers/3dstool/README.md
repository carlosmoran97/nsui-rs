# NSUI 3dstool in Rust

Pure Rust translation of the NCCH/CXI, ExeFS and IVFC RomFS build path in [dnasdw/3dstool](https://github.com/dnasdw/3dstool), using the locally retained v1.2.6 source at commit `e31a569b130d30eccd3f41ef5691cb2aca77e4f6`. The original MIT notice is retained in `LICENSE`.

The library never launches a helper executable, calls C through FFI, reads cryptographic key stores, or accesses the network. Native 3dstool appears only in optional differential tests.

## Library interface

```rust,ignore
nsui_3dstool::run(&args, working_directory)?;
```

`run` returns diagnostic text. Relative paths resolve against the supplied directory without changing process-wide state. The crate also exposes `create_ncch`, `extract_ncch`, `create_exefs`, `extract_exefs`, `create_romfs`, `extract_romfs`, and `verify_romfs` for direct format access.

## Supported commands

- `-xtf cxi|cfa file` with `--header`, `--exh`/`--extendedheader`, `--logo`, `--plain`, `--exefs`, and `--romfs`.
- `-ctf cxi|cfa file` with those section inputs and `--not-encrypt`. Creation always produces an unencrypted container with recalculated offsets, sizes and hashes.
- `-xtf exefs file --exefs-dir dir --header header` for raw section extraction, preserving compressed `.code` bytes.
- `-xutf exefs ...` for bounds-checked backwards LZ77/BLZ decompression of the first section.
- `-ctf exefs file --exefs-dir dir --header header`, including per-section SHA-256 hashes and alignment.
- `-xtf romfs file --romfs-dir dir` and `-ctf romfs file --romfs-dir dir`, including UTF-16LE names, hash buckets, 16-byte file alignment, and the full three-level IVFC SHA-256 tree.
- `--help`/`-h` and `-v`/`--verbose` compatibility.

RomFS creation follows the upstream case-insensitive ordering, NFC filename normalization and removal of empty directories. Filesystems containing symlinks, colliding case/normalization names, traversal names, invalid metadata, cycles or inconsistent hashes are rejected. Input/output size is limited to 1 GiB and directory nesting to 128 levels.

The current NSUI application's required 3dstool workflow is supported. This does **not** claim full upstream CLI parity: NCCH encryption/decryption, CCI/NCSD containers, external key downloading, standalone compression encoders, patch/remap/locking tools and banner-model editing are not implemented. Unknown options return explicit errors.

## Verification

```sh
cargo test --manifest-path helpers/3dstool/Cargo.toml --offline
# Optional, requires the locally retained C++ reference executable and NSUI base assets:
cargo test --manifest-path helpers/3dstool/Cargo.toml --offline --test formats -- --ignored --nocapture
```

Six generated-data tests cover filesystem roundtrips, raw code retention, hash verification and corruption rejection, malformed containers, empty RomFS, and symlink rejection. Optional differential tests compare generated ExeFS/RomFS and rebuilt CXI output byte-for-byte against native 3dstool; all 38 locally available NSUI base CXIs matched. A BLZ test decodes reference-compressed code back to its original bytes. These are format/build checks, not physical 3DS compatibility tests.
