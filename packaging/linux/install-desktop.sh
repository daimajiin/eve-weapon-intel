#!/usr/bin/env bash
# Optional user-local installation from the extracted Linux release archive.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

bin_dir="$HOME/.local/bin"
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
binary="$bin_dir/eve-weapon-intel"
desktop="$data_dir/applications/eve-weapon-intel.desktop"

# Desktop Entry Exec has two escaping layers: first exec argument quoting,
# then desktop-file value escaping. '%' must not become a field code.
case "$binary" in
    *$'\n'*|*$'\r'*|*$'\t'*) echo "Unsupported control character in executable path." >&2; exit 1 ;;
esac
quoted="${binary//%/%%}"
quoted="${quoted//\\/\\\\}"
quoted="${quoted//\"/\\\"}"
quoted="${quoted//\$/\\\$}"
quoted="${quoted//\`/\\\`}"
quoted="${quoted//\\/\\\\}"

install -Dm755 eve-weapon-intel "$binary"
install -Dm644 eve-weapon-intel.png "$data_dir/icons/hicolor/256x256/apps/eve-weapon-intel.png"
mkdir -p "$(dirname "$desktop")"
while IFS= read -r line; do
    case "$line" in
        Exec=*) printf 'Exec="%s"\n' "$quoted" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < eve-weapon-intel.desktop > "$desktop"
chmod 644 "$desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$data_dir/applications" >/dev/null 2>&1 || true
fi
printf 'Installed EVE Weapon Intel in the application menu.\nExecutable: %s\n' "$binary"
