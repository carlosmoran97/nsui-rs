#!/bin/bash
# Direct Rust PE/.NET data extraction; no .NET SDK, ILSpy, Python or network.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
if test "$#" -ne 1 || ! test -f "$1"; then
    printf 'Usage: %s "/path/to/New Super Ultimate Injector for 3DS.exe"\n' "$0" >&2
    exit 1
fi
task_input="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
cd "$task_root"
cargo run --frozen --release --package nsui --bin nsui -- \
    import-resources "$task_input" --output "$task_root/assets"
