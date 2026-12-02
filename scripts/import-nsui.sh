#!/bin/bash
# Import the user's local NSUI resources without running the Windows executable.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
if test "$#" -ne 1 || ! test -f "$1"; then
    printf 'Usage: %s "/path/to/New Super Ultimate Injector for 3DS.exe"\n' "$0" >&2
    exit 1
fi
task_input="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
if test -x "$task_root/tools/dotnet/dotnet"; then
    task_dotnet="$task_root/tools/dotnet/dotnet"
    export DOTNET_ROOT="$task_root/tools/dotnet"
elif command -v dotnet >/dev/null 2>&1; then
    task_dotnet="$(command -v dotnet)"
else
    printf 'Install the .NET 8 SDK first: https://dotnet.microsoft.com/en-us/download/dotnet/8.0\n' >&2
    exit 1
fi
export DOTNET_CLI_HOME="$task_root/tools/dotnet-home"
export DOTNET_CLI_TELEMETRY_OPTOUT=1
export DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1
mkdir -p "$task_root/tools" "$task_root/reverse-engineering"
if ! test -x "$task_root/tools/ilspy/ilspycmd"; then
    "$task_dotnet" tool install ilspycmd --version 9.1.0.7988 --tool-path "$task_root/tools/ilspy"
fi
"$task_root/tools/ilspy/ilspycmd" --disable-updatecheck -p \
    -o "$task_root/reverse-engineering/decompiled" "$task_input"
python3 "$task_root/scripts/extract_resources.py" \
    "$task_root/reverse-engineering/decompiled/New_Super_Ultimate_Injector_for_3DS.Properties.Resources.resx" \
    "$task_root/assets"
printf 'Imported local NSUI resources. Next: ./scripts/bootstrap-tools.sh\n'
