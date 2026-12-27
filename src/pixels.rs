//! The pixels of one screen on their way to the compositor.

use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::process::{Command, Stdio};

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_buffer, wl_shm};

use crate::picture::{self, Size};
use crate::screens::{State, Use};

type Error = Box<dyn std::error::Error>;

/// The pixels of one size, in a file that is only in memory. It is gone when
/// this is dropped and the compositor has taken its copy.
pub struct Pixels {
    file: File,
    size: Size,
}

impl Pixels {
    pub fn render(path: &str, screen: Size) -> Result<Pixels, Error> {
        let mut file =
            File::from(memfd_create("light-wallpaper", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?);
        let output = Command::new("/proc/self/exe")
            .arg("render")
            .arg(path)
            .args([screen.0.to_string(), screen.1.to_string()])
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(Stdio::piped())
            .spawn()?
            .wait_with_output()?;
        if !output.status.success() {
            let reason = String::from_utf8_lossy(&output.stderr);
            let reason = reason.trim().trim_start_matches("light-wallpaper: ").to_string();
            return Err(if reason.is_empty() { output.status.to_string() } else { reason }.into());
        }
        let size = picture::size_of(&mut file)?;
        keep_length(&file)?;
        Ok(Pixels { file, size })
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn buffer(&self, shm: &wl_shm::WlShm, queue: &QueueHandle<State>) -> wl_buffer::WlBuffer {
        buffer(&self.file, self.size, wl_shm::Format::Xrgb8888, Use::Picture, shm, queue)
    }
}

/// Pixels that start out clear and are filled in bit by bit.
pub struct Sheet {
    file: File,
    size: Size,
}

impl Sheet {
    pub fn new(size: Size) -> io::Result<Sheet> {
        let file = File::from(memfd_create(
            "light-wallpaper-reveal",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        file.set_len(u64::from(size.0) * u64::from(size.1) * 4)?;
        keep_length(&file)?;
        Ok(Sheet { file, size })
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn buffer(
        &self,
        shm: &wl_shm::WlShm,
        screen: u32,
        queue: &QueueHandle<State>,
    ) -> wl_buffer::WlBuffer {
        buffer(&self.file, self.size, wl_shm::Format::Argb8888, Use::Sheet(screen), shm, queue)
    }
}

/// A file that shrinks would crash the compositor. Not sealed against writing:
/// compositors map it for both, and that would fail.
fn keep_length(file: &File) -> io::Result<()> {
    fcntl_add_seals(file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL)?;
    Ok(())
}

fn buffer(
    file: &File,
    size: Size,
    format: wl_shm::Format,
    purpose: Use,
    shm: &wl_shm::WlShm,
    queue: &QueueHandle<State>,
) -> wl_buffer::WlBuffer {
    // `picture::size_of` checked that these fit.
    let (width, height) = (size.0 as i32, size.1 as i32);
    let pool = shm.create_pool(file.as_fd(), width * height * 4, queue, ());
    let buffer = pool.create_buffer(0, width, height, width * 4, format, queue, purpose);
    pool.destroy();
    buffer
}
