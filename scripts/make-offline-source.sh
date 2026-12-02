#!/bin/bash
# Create a private, self-contained source bundle using only files already here.
# The optional --with-assets adds locally imported NSUI data, never to Git.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$task_root"
task_assets=0
if test "${1:-}" = --with-assets; then task_assets=1; shift; fi
if test "$#" -gt 1; then
    printf 'Usage: %s [--with-assets] [output.tar.gz]\n' "$0" >&2
    exit 1
fi
test -d vendor || { printf 'Missing vendor/ dependency sources.\n' >&2; exit 1; }
task_output="${1:-$task_root/offline-source/nsui-rust-source.tar.gz}"
mkdir -p "$(dirname "$task_output")"
task_stage="$(mktemp -d "${TMPDIR:-/private/tmp}/nsui-source.XXXXXX")"
trap 'rm -rf "$task_stage"' EXIT
mkdir -p "$task_stage/nsui-rs/assets/fonts"
cp Cargo.toml Cargo.lock README.md .gitignore .gitattributes "$task_stage/nsui-rs/"
for task_dir in src tests scripts notices .cargo vendor; do
    cp -R "$task_dir" "$task_stage/nsui-rs/$task_dir"
done
mkdir -p "$task_stage/nsui-rs/helpers" "$task_stage/nsui-rs/reverse-engineering"
for task_dir in 3dstool makerom bannertool ctrtool; do
    mkdir -p "$task_stage/nsui-rs/helpers/$task_dir"
    for task_file in "helpers/$task_dir/"*; do
        if test -f "$task_file"; then
            case "$task_file" in */Cargo.lock|*.log) continue ;; esac
            cp "$task_file" "$task_stage/nsui-rs/helpers/$task_dir/"
        fi
    done
    cp -R "helpers/$task_dir/src" "$task_stage/nsui-rs/helpers/$task_dir/src"
    if test -d "helpers/$task_dir/tests"; then cp -R "helpers/$task_dir/tests" "$task_stage/nsui-rs/helpers/$task_dir/tests"; fi
done
cp reverse-engineering/provenance.json reverse-engineering/PORTING.md "$task_stage/nsui-rs/reverse-engineering/"
if test "$task_assets" = 1; then
    test -f assets/icon_bin_template.bin || { printf 'Import your local NSUI resources first.\n' >&2; exit 1; }
    cp -R assets/. "$task_stage/nsui-rs/assets/"
else
    cp assets/fonts/* "$task_stage/nsui-rs/assets/fonts/"
    cp assets/manifest.json "$task_stage/nsui-rs/assets/manifest.json"
fi
tar -czf "$task_output" -C "$task_stage" nsui-rs
printf 'Offline source bundle: %s\n' "$task_output"
if test "$task_assets" = 1; then printf 'Includes private NSUI resources for local use; keep this bundle local.\n'; fi
