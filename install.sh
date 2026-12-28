#!/usr/bin/env bash
# Downloads the painter and lets the plugin draw the wallpaper. Run it again after an
# update. It never calls sudo.
#
#   ./install.sh              download, install, enable
#   ./install.sh --build      the same, but build the painter here, with Rust and C++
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

# The painter that GitHub built from the source of this version. Files of a release
# can be replaced, so only one with the checksum in this repository is installed.
download() {
  local version file
  version=$(jq -r .version "$here/manifest.json")
  file=light-wallpaper-$(uname -m).so
  files=$(mktemp -d)
  trap 'rm -rf -- "$files"' EXIT
  curl -fsSL --proto '=https' --output "$files/$file" \
    "https://github.com/lucarlig/omarchy-light-wallpaper/releases/download/v$version/$file" ||
    fail "cannot download version $version for $(uname -m). To build it here instead: ./install.sh --build"
  (cd "$files" && sha256sum --check --strict --quiet --ignore-missing "$here/module.sha256") ||
    fail "the download does not have the checksum in module.sha256, so it was not installed"
  install -Dm755 "$files/$file" "$here/module/liblight_wallpaper.so.new"
  mv -- "$here/module/liblight_wallpaper.so.new" "$here/module/liblight_wallpaper.so"
  install -m644 "$here/qt/qmldir" "$here/module/qmldir"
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
  "" | --build) ;;
  *) fail "unknown option: $1" ;;
esac

if [[ -z ${1:-} ]]; then
  download
else
  for tool in cargo g++ pkg-config; do
    command -v "$tool" >/dev/null || fail "$tool is missing. Install it with: omarchy pkg add rust base-devel"
  done
  # Built outside the plugin folder: the shell reloads the plugin whenever a file
  # in here changes.
  CARGO_TARGET_DIR="$cache/target" "$here/build.sh" "$here/module"
fi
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
