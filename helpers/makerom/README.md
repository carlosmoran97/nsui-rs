# nsui-makerom

Rust translation of the unencrypted NCCH-to-CIA packaging workflow in [Project_CTR makerom](https://github.com/3DSGuy/Project_CTR/tree/makerom-v0.19.0/makerom), using the locally available source at commit `e8f5f529c54ff9b22a2491a480ffa69206bf7b19`. Attribution and the upstream MIT license are retained in `LICENSE`.

The implementation builds the CIA header and content bitmap, certificate chain, ticket and sparse content-rights blocks, TMD with its two levels of content hashes, content records, and the optional CIA metadata region containing the dependency list, core version, and SMDH icon. It signs the ticket and TMD in Rust with RSA-2048 PKCS#1 v1.5/SHA-256 using Project_CTR's deliberately public **test PKI** key. The source constants in `src/test_pki.rs` come only from upstream's `pki/test.h`; no production/development AES key material, proprietary NSUI templates, or native binaries are included.

There is no native code, FFI, executable invocation, or network access in the library or CLI. Rust dependencies are `anyhow`, `sha2`, and `num-bigint`. The parent repository vendors the dependency closure for offline builds.

## API and CLI

```rust,ignore
nsui_makerom::run(&arguments, working_directory)?;
// In-memory alternative:
nsui_makerom::build_cia(&contents, &options)?;
```

```sh
makerom -f cia -ignoresign -ver 2100 -content app.cxi:0:0 -o app.cia
```

Supported: one or more unencrypted NCCH CXI/CFA images with a common program ID; arbitrary unique content IDs and sparse indices; `-f cia`, `-content`/`-i file:index[:id]`, `-o`, `-ver`, `-major`/`-minor`/`-micro`, `-dlc`, `-target t`, `-ignoresign`, `-v`, and help/version flags. Inputs are hash-checked, preserved byte-for-byte, sorted by content index, and limited to a total CIA size of 2 GiB. Outputs are reproducible: the otherwise-unused plaintext-content ticket key and ticket ID are derived from the first content's SHA-256 instead of random bytes.

The output uses test signatures and requires custom firmware. It does not provide Nintendo production signatures or claim physical-console compatibility. Unsupported upstream workflows fail explicitly: encrypted NCCH/CIA, production/development keysets, ELF/RSF compilation, CCI/SRL import or creation, and content with differing program IDs. Existing NCCH signatures are not authenticated; `-ignoresign` is accepted for compatibility with the application's CFW build workflow. This is a replacement for NSUI's packaging path, not a claim of full upstream makerom CLI parity.

Upstream's test PKI retains the original public certificate chain while using a different public fallback RSA signing key. Consequently the generated ticket/TMD signatures verify against the fallback **test key**, but do **not** verify against the public keys embedded in that certificate chain. This port intentionally preserves that upstream CFW behavior and its byte-for-byte signed-TMD parity. A successful content/hash verification must not be described as certificate authentication or Nintendo authenticity; a verifier enforcing embedded-certificate signatures should report these signatures as invalid.

## Verification

Ordinary Rust tests use generated fixtures and require no external tools. They cover ticket/TMD signatures against the test signing key, the expected mismatch against embedded-certificate keys, content hashes, sparse indices, DLC flags, metadata, malformed input rejection, version 2.3.4, and CLI path handling. An optional ignored differential test compares the **entire signed TMD and metadata region** against the original makerom `-target t` output and asks upstream ctrtool to parse the Rust-built CIA. The native tools are used only by that test.
