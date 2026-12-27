# Light Wallpaper

Omarchy's wallpaper, without the memory. It looks and works the same: the slanted
reveal, theme switches, video wallpapers and double-clicks on the desktop.

The Omarchy shell draws the wallpaper in a Qt window as large as the screen. Such a
window keeps several buffers of that size, even for a picture that never changes, and
a transition needs many more. On a computer where the graphics chip shares the memory,
that is memory nobody else can have.

Here a small Rust program hands the picture to the compositor once and keeps nothing.
It also moves the transitions, with ordinary memory that it gives back right after.

## What it saves

Measured with a 3456x2234 screen on an Apple M1 Pro, in a separate test session (sway)
with a small bar and the wallpaper as all there is:

| | Omarchy's own | Light Wallpaper |
|---|---|---|
| Graphics memory after the start | 189 MB | 15 MB |
| after some wallpaper switches | 374 to 508 MB | 15 to 16 MB |
| Memory of the shell | 92 MB | 47 MB |
| Memory of the program | | 1 MB |

The compositor keeps one copy of the picture, about 30 MB for this screen. That is on
top of the right column.

The numbers after a switch are that high because the graphics driver of these computers
(mesa-aurora) does not get all of its memory back from the kernel. Other computers may
save less there.

A switch takes 0.15 seconds of processor time and runs at the 120 Hz of the screen.

## Setup

Needs Omarchy with its shell (made from version 4.6.3-1) and Rust (`omarchy pkg add rust`).

```bash
git clone https://github.com/lucarlig/omarchy-light-wallpaper ~/.config/omarchy/plugins/io.github.lucarlig.light-wallpaper
cd ~/.config/omarchy/plugins/io.github.lucarlig.light-wallpaper
./install.sh
omarchy restart shell
```

The plugin takes the place of `omarchy.background`. To go back:

```bash
./install.sh --uninstall
omarchy restart shell
```

## How it works

- `Background.qml` is Omarchy's wallpaper service. It starts `bin/light-wallpaper` and
  tells it what to draw.
- The program has a surface behind the windows on every screen. A second process decodes
  the picture (BMP, GIF, JPEG, PNG or WebP), scales it to the screen and ends, so the one
  that stays never holds a decoder. Once the compositor has its copy, the pixels are gone.
- For a transition, the new picture lies over the old one, clear at first. Every frame
  fills in only what the cut has opened since the last one.
- When the program cannot read a picture, ends or does not answer, Omarchy's own drawing
  takes over, and hands back once the program works again. After four failures in ten
  minutes it stays with Omarchy's own.
- Video wallpapers are drawn by OWE, as before.

One difference: the lock screen cannot borrow the decoded picture from the desktop any
more, so it decodes its own.

Omarchy updates its wallpaper service from time to time. This copy does not follow by
itself.

## Run

The shell starts the program. To talk to it by hand (it draws over the wallpaper until
its input ends):

```bash
(echo "show 1 /path/to/picture.jpg"; sleep 5) | bin/light-wallpaper
```

`src/main.rs` lists the requests and the answers.

## Test

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
omarchy plugin validate "$PWD"
```

## License

MIT. `Background.qml` comes from [Omarchy](https://github.com/omacom/omarchy).
