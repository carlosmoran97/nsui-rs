# ctrtool-rs

Pure Rust implementation of the unencrypted 3DS inspection/extraction workflows used around NSUI. The public `run(args: &[String], working_dir: &Path) -> anyhow::Result<String>` API and `ctrtool` binary run without C/C++, FFI, external executables, downloaded keys, or network access.

Format layouts follow [Project_CTR/ctrtool](https://github.com/3DSGuy/Project_CTR/tree/master/ctrtool) and its MIT-licensed libnintendo-n3ds definitions. The retained upstream MIT notice is in `LICENSE`. RomFS extraction and verification use the sibling Rust `nsui-3dstool` library in-process.

## Supported

- CIA header, certificate chain, ticket, title metadata, enabled content records, metadata footer, and extraction using the original `PREFIX.INDEX.CONTENTID` filename convention.
- CIA content SHA-256, ticket/TMD title ID/version consistency, TMD content-info table and chunk-group hashes, duplicate record and enabled-index checks.
- RSA PKCS#1 v1.5 SHA-256 verification of CIA tickets, TMD headers, and child certificates against embedded RSA public keys. Signature status is reported separately from structural/hash validity.
- Unencrypted NCCH/CXI/CFA headers and sections: exheader, logo, plain region, ExeFS, and RomFS. Checks offsets, bounds, overlap, declared size, exheader digest, and filesystem superblock hashes.
- ExeFS entry inspection, section hashes, listing, native ctrtool-style `name.bin` extraction, and optional BLZ decompression for `.code`.
- IVFC RomFS full hash-tree verification, extraction, and recursive file listing through the Rust 3dstool library.
- Standalone TMD, ticket, and exheader metadata inspection.
- `--help`, `--version`, `--intype`/`-t`, `--verify`/`-y`, `--quiet`, `--raw`, `--plain`, `--ncch`/`-n`, `--contents`/`--content`, section output paths, filesystem output paths, and `--strict-signatures`. Long options accept `--name=value` or separate values.

## Verification semantics

`--verify` rejects malformed structures and content/hash corruption, and reports each embedded-certificate RSA signature as `GOOD` or `FAIL`. Homebrew/CFW packages can have correct contents while their signatures fail: upstream makerom's deliberately public test key differs from the public keys retained in its packaged certificate chain. This is reported explicitly rather than described as authentic Nintendo content.

`--strict-signatures` additionally rejects a CIA when an embedded-certificate signature fails. It does **not** establish a trusted Nintendo root certificate or validate NCCH access-descriptor/header signatures. Those trust checks are always reported as `NOT CHECKED`. Standalone tickets/TMDs lack an enclosing certificate chain, so their signatures are reported as unchecked; strict signature mode requires a CIA.

## Limits

This is a focused Rust port for the current NSUI workflow, not every upstream CTRTool command. It does not decrypt encrypted CIA/NCCH content, load keys/seeds, inspect CCI/NCSD/FIRM/CRR, decode standalone LZSS, validate ECC or SHA-1 RSA signatures, or process raw level-3 RomFS without its IVFC wrapper. Unsupported operations fail explicitly; there is no external fallback.

The top-level reader is limited to 2 GiB. Filesystem extraction inherits 3dstool's 1-GiB and nesting limits. Extraction rejects unsafe archive entry names, symlink destinations, overlapping regions, duplicate output names, and replacement of the input file. Explicit output directories are caller-selected paths.

## Tests

```sh
cargo test --offline -p nsui-ctrtool
cargo clippy --offline -p nsui-ctrtool --all-targets -- -D warnings
# Optional local C/C++ tools and NSUI resources are reference oracles only:
cargo test --offline -p nsui-ctrtool --test formats -- --ignored --nocapture
```

Self-contained tests generate a signed test-PKI CIA with the sibling Rust makerom, verify its structural/hash integrity and expected signature status, extract its contents and metadata, detect modified content/TMD records, exercise pure Rust filesystem extraction, and reject truncated/path-escape inputs. The optional reference test compares extracted CIA content byte-for-byte with native ctrtool and verifies NCCH/ExeFS/IVFC data in all 38 local NSUI base CIAs.
