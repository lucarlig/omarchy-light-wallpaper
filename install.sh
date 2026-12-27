#!/usr/bin/env bash
# Builds the program and lets the plugin draw the wallpaper. Run it again after an
# update. It never calls sudo.
#
#   ./install.sh              build, install, enable
#   ./install.sh --uninstall  give the wallpaper back to Omarchy
set -euo pipefail

id="io.github.lucarlig.light-wallpaper"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/light-wallpaper"
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)

fail() {
  printf 'install.sh: %s\n' "$*" >&2
  exit 1
}

has_plugin() {
  omarchy plugin list --json | jq -e --arg id "$id" "any(.[]; .id == \$id $1)" >/dev/null
}

[[ ${here##*/} == "$id" ]] || fail "clone the repository into ~/.config/omarchy/plugins/$id"

case "${1:-}" in
  --uninstall)
    omarchy plugin disable "$id"
    rm -rf -- "$cache"
    echo "Omarchy draws the wallpaper again after: omarchy restart shell"
    echo "To delete the plugin: omarchy plugin remove $id"
    exit 0
    ;;
  "") ;;
  *) fail "unknown option: $1" ;;
esac

command -v cargo >/dev/null || fail "Rust is missing. Install it with: omarchy pkg add rust"

# Built outside the plugin folder: the shell reloads the plugin whenever a file
# in here changes.
CARGO_TARGET_DIR="$cache/target" cargo build --release --locked --manifest-path "$here/Cargo.toml"
mkdir -p "$here/bin"
install -m755 "$cache/target/release/light-wallpaper" "$here/bin/light-wallpaper.new"
mv -- "$here/bin/light-wallpaper.new" "$here/bin/light-wallpaper"

omarchy plugin validate "$here"
omarchy-shell shell rescanPlugins
for _ in {1..50}; do
  has_plugin "" && break
  sleep 0.2
done
has_plugin "and .enabled" || omarchy plugin enable "$id"

echo
echo "Installed. To start it now: omarchy restart shell"
