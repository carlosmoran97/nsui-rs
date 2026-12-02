#!/bin/bash
# Build the four Rust compatibility CLIs entirely from local source.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$task_root"
test -d vendor || {
    printf 'The offline vendor directory is missing. Use the complete source checkout or offline source bundle.\n' >&2
    exit 1
}
cargo build --frozen --release --workspace --bins
mkdir -p tools/rust/bin
for task_name in 3dstool makerom bannertool ctrtool; do
    cp "target/release/$task_name" "tools/rust/bin/$task_name"
done
printf 'Built four Rust helpers in %s/tools/rust/bin (no downloads).\n' "$task_root"
