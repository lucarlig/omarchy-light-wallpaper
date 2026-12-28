#!/usr/bin/env bash
# Builds the painter as a QML module in a folder of its own.
#
#   ./build.sh FOLDER   cargo's files go to CARGO_TARGET_DIR, or target/
#
# CPPFLAGS, CXXFLAGS and LDFLAGS count too, for a package.
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
[[ $# == 1 ]] || { echo "usage: build.sh FOLDER" >&2; exit 1; }
target=${CARGO_TARGET_DIR:-$here/target}
work=$target/qt
mkdir -p "$1" "$work"

CARGO_TARGET_DIR=$target cargo build --release --locked --manifest-path "$here/Cargo.toml"

read -ra flags < <(pkg-config --cflags Qt6Qml)
read -ra cxxflags <<<"${CPPFLAGS:-} ${CXXFLAGS:--O2} ${LDFLAGS:-}"
read -ra libs < <(pkg-config --libs Qt6Qml)
moc=$(pkg-config --variable=libexecdir Qt6Core)/moc
"$moc" "${flags[@]}" "$here/qt/painter.h" -o "$work/moc_painter.cpp"
"$moc" "${flags[@]}" "$here/qt/painter.cpp" -o "$work/painter.moc"
# Only what Qt looks for can be seen from outside, so nothing here gets mixed up
# with the shell's own functions.
"${CXX:-g++}" -std=c++20 "${cxxflags[@]}" -Wall -Wextra -fPIC -shared -fvisibility=hidden -I"$here/qt" -I"$work" \
  "$here/qt/painter.cpp" "$work/moc_painter.cpp" "$target/release/liblight_wallpaper.a" \
  "${flags[@]}" "${libs[@]}" -Wl,--gc-sections,--exclude-libs,ALL,-z,defs -s -o "$1/liblight_wallpaper.so.new"
mv -- "$1/liblight_wallpaper.so.new" "$1/liblight_wallpaper.so"
install -m644 "$here/qt/qmldir" "$1/qmldir"
