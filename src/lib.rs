//! Draws a still wallpaper once and then keeps almost nothing in memory.
//!
//! It runs as one thread inside the Omarchy shell, with its own connection to the
//! compositor. The shell talks to it over a socket, in lines:
//!
//! ```text
//! show 7 /path/to/picture         draw this one; 7 names the request
//! reveal 8 840 /path/to/picture   the same, opening from the middle in 840 ms
//! prepare /path/to/picture        have it ready, `reveal` or `show` comes soon
//! forget                          it does not
//! hide                            show only the frame until the next `show`, as at first
//! frame 48 ff101315               a border of 48 units over it all, in this color
//!
//! started 8          the picture begins to show
//! ready 7            it is on every screen
//! failed 7 reason    it cannot be read, and the one before stays
//! click left         a double click on the desktop (or "right")
//! ```
//!
//! It ends when the shell closes the socket. When it ends by itself, it closes the
//! socket, and the shell starts it again.

mod clicks;
mod over;
mod picture;
mod pixels;
mod requests;
mod reveal;
mod screens;

use std::ffi::c_int;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Starts the thread, and tells whether that worked. The socket is closed when it
/// did not.
///
/// # Safety
///
/// `socket` is an open Unix socket that nobody else closes or uses after this.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn light_wallpaper_start(socket: c_int) -> bool {
    // SAFETY: the caller gives the socket away, as asked for above.
    let socket = UnixStream::from(unsafe { OwnedFd::from_raw_fd(socket) });
    let run = move || {
        // A mistake in here must not take the bar and the lock screen with it.
        if let Ok(Err(error)) = catch_unwind(AssertUnwindSafe(|| screens::run(socket))) {
            eprintln!("light-wallpaper: {error}");
        }
    };
    std::thread::Builder::new().name("wallpaper".into()).spawn(run).is_ok()
}
