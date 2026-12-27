#!/usr/bin/env bash
# Builds the painter and lets the plugin draw the wallpaper. Run it again after an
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
for tool in g++ pkg-config; do
  command -v "$tool" >/dev/null || fail "$tool is missing. Install it with: omarchy pkg add base-devel"
done

# Built outside the plugin folder: the shell reloads the plugin whenever a file
# in here changes.
CARGO_TARGET_DIR="$cache/target" "$here/build.sh" "$here/module"
# From before 0.2.0, when the painter was a program of its own.
rm -f -- "$here/bin/light-wallpaper"
[[ ! -d $here/bin ]] || rmdir --ignore-fail-on-non-empty -- "$here/bin"

omarchy plugin validate "$here"
omarchy-shell shell rescanPlugins
for _ in {1..50}; do
  has_plugin "" && break
  sleep 0.2
done
has_plugin "and .enabled" || omarchy plugin enable "$id"

echo
echo "Installed. To start it now: omarchy restart shell"
