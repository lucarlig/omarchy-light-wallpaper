//! Draws a still wallpaper once and then keeps almost nothing in memory.
//!
//! The Omarchy shell starts it and talks to it in lines:
//!
//! ```text
//! show 7 /path/to/picture         draw this one; 7 names the request
//! reveal 8 840 /path/to/picture   the same, opening from the middle in 840 ms
//! prepare /path/to/picture        have it ready, `reveal` or `show` comes soon
//! forget                          it does not
//!
//! started 8          the picture begins to show
//! ready 7            it is on every screen
//! failed 7 reason    it is not, and the one before stays
//! click left         a double click on the desktop (or "right")
//! ```
//!
//! It ends when its input does, so it cannot outlive the shell.

mod clicks;
mod picture;
mod pixels;
mod requests;
mod reveal;
mod screens;

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::ExitCode;

fn render(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let [path, width, height] = args else {
        return Err("usage: render PICTURE WIDTH HEIGHT".into());
    };
    let number = |text: &OsString| text.to_str().and_then(|text| text.parse().ok()).filter(|n| *n > 0);
    let screen = number(width).zip(number(height)).ok_or("the size is not a number")?;
    // Not `io::stdout`, which would look for line ends in the pixels.
    let mut out = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    picture::render(Path::new(path), screen, &mut out)
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.first().and_then(|arg| arg.to_str()) {
        None => screens::run(),
        Some("render") => render(&args[1..]),
        Some("--version") => {
            println!("light-wallpaper {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(_) => Err("usage: light-wallpaper, with the requests on its input".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("light-wallpaper: {error}");
            ExitCode::FAILURE
        }
    }
}
