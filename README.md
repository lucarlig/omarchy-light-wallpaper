# Light Wallpaper

[![CI](https://github.com/lucarlig/omarchy-light-wallpaper/actions/workflows/ci.yml/badge.svg)](https://github.com/lucarlig/omarchy-light-wallpaper/actions/workflows/ci.yml)

Omarchy's wallpaper, without the memory. It looks and works the same: the slanted
reveal, theme switches, video wallpapers and double-clicks on the desktop.

The Omarchy shell draws the wallpaper in a Qt window as large as the screen. Such a
window keeps several buffers of that size, even for a picture that never changes, and
a transition needs many more. On a computer where the graphics chip shares the memory,
that is memory nobody else can have.

Here a small Rust module does it, as one thread inside the shell. It hands the picture
to the compositor once and keeps nothing. It also moves the transitions, with ordinary
memory that it gives back right after.

## What it saves

Measured with a 3456x2234 screen on an Apple M1 Pro, in a separate test session (sway)
with the wallpaper and the lock screen's service as all there is:

| | Omarchy's own | Light Wallpaper |
|---|---|---|
| Graphics memory after the start | 210 MB | 0 MB |
| after some wallpaper switches | 428 to 500 MB | 0 MB |
| Memory of the shell | 78 MB | 33 MB |

The compositor keeps one copy of the picture, about 30 MB for this screen. That is on
top of the right column.

The numbers after a switch are that high because the graphics driver of these computers
(mesa-aurora) does not get all of its memory back from the kernel. Other computers may
save less there.

## Setup

Needs Omarchy with its shell (made from version 4.6.3-1).

```bash
git clone https://github.com/lucarlig/omarchy-light-wallpaper ~/.config/omarchy/plugins/io.github.lucarlig.light-wallpaper
cd ~/.config/omarchy/plugins/io.github.lucarlig.light-wallpaper
./install.sh
omarchy restart shell
```

GitHub builds the module from the source of each version, for x86_64 and ARM computers
([releases](https://github.com/lucarlig/omarchy-light-wallpaper/releases)). The installer takes
a download only if it has the checksum in [module.sha256](module.sha256), which is part of this
repository. To see for yourself which commit a file was built from:

```bash
gh attestation verify module/liblight_wallpaper.so --repo lucarlig/omarchy-light-wallpaper
```

To build it on your computer instead, run `./install.sh --build`. That needs Rust and a C++ compiler
(`omarchy pkg add rust base-devel`).

To update, run `git pull && ./install.sh && omarchy restart shell`.

The plugin takes the place of `omarchy.background`. To go back:

```bash
./install.sh --uninstall
omarchy restart shell
```

## How it works

- `Background.qml` is Omarchy's wallpaper service, without its Qt windows. It loads the painter
  as a QML module and tells it what to draw. There is no extra process.
- The painter (`src/`) has its own connection to the compositor, and a surface behind the
  windows on every screen. It draws everything that lies on the desktop: the picture, the
  transitions and the frame of a theme that has one. It decodes the picture (BMP, GIF, JPEG, PNG or WebP), scales it
  to the screen and hands it over. Once the compositor has its copy, the pixels are gone.
- `qt/` is the little C++ that Qt needs to load it.
- For a transition, the new picture lies over the old one, clear at first. Every frame
  fills in only what the cut has opened since the last one.
- The lock screen blurs the wallpaper until no detail is left. The service keeps a copy a
  quarter as wide and high as the screen, in the compositor's units, ready for it (0.5 MB
  here), so locking decodes nothing. Against the full picture, no pixel of the lock screen
  was more than 3 of 255 steps off, on six of Omarchy's wallpapers.
- When the painter cannot read a picture, the one before stays. When it stops or does not
  answer, the service starts it again.
- Video wallpapers are drawn by OWE, as before. The painter puts something clear over them,
  for the double-clicks and the frame.

Omarchy updates its wallpaper service from time to time. This copy does not follow by
itself.

## Run

The shell loads the module. `src/lib.rs` lists what the two tell each other.

To build the module alone:

```bash
./build.sh module
```

## Test

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo deny check
omarchy plugin validate "$PWD"
```

GitHub runs the same checks on every push. To release, set the version in `manifest.json` and
`Cargo.toml`, then push the tag `v` and that version, and nothing else: GitHub builds the files and
publishes them. Then save the release's `SHA256SUMS` as `module.sha256`, commit, and push `main`.
GitHub checks there that these files were built from the tag.

## License

MIT. `Background.qml` comes from [Omarchy](https://github.com/omacom/omarchy).
