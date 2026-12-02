#!/bin/bash
# Requires an already installed Rust toolchain and the platform's system SDK.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$task_root"
test -d vendor || {
    printf 'Missing vendor/. Use the full source checkout or offline source bundle.\n' >&2
    exit 1
}
cargo build --frozen --release --workspace --bins
printf 'Built NSUI and all four Rust helpers using local source only.\n'
