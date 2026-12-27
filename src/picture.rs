//! Turns a wallpaper file into the pixels of one screen.
//!
//! This runs in a process of its own that ends right after (`light-wallpaper
//! render`), so the one that stays never holds a decoder or a decoded picture.

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use fast_image_resize::images::Image;
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageReader};

type Error = Box<dyn std::error::Error>;

/// Width and height.
pub type Size = (u32, u32);

/// Behind the pixels: their width and height.
const TRAILER: usize = 8;

/// The part of the picture that covers a screen of `screen` pixels, and the size
/// to store it at. A picture smaller than the screen stays as it is: the
/// compositor scales it up, and that costs no memory.
fn cover(picture: Size, screen: Size) -> ((f64, f64, f64, f64), Size) {
    let [pw, ph, sw, sh] = [picture.0, picture.1, screen.0, screen.1].map(f64::from);
    let scale = (sw / pw).max(sh / ph);
    let (width, height) = ((sw / scale).min(pw), (sh / scale).min(ph));
    let part = ((pw - width) / 2.0, (ph - height) / 2.0, width, height);
    let size = if scale > 1.0 { (width.round() as u32, height.round() as u32) } else { screen };
    (part, (size.0.max(1), size.1.max(1)))
}

fn decode(path: &Path) -> Result<Image<'static>, Error> {
    let picture = ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let has_alpha = picture.color().has_alpha();
    let (width, height) = (picture.width(), picture.height());
    let pixels = if has_alpha {
        // There is nothing behind a wallpaper, so what shines through is black.
        let mut pixels = picture.into_rgba8();
        for pixel in pixels.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            for color in &mut pixel.0[..3] {
                *color = ((u16::from(*color) * alpha + 127) / 255) as u8;
            }
        }
        DynamicImage::from(pixels).into_rgb8()
    } else {
        picture.into_rgb8()
    };
    Ok(Image::from_vec_u8(width, height, pixels.into_raw(), PixelType::U8x3)?)
}

/// Writes the pixels as the compositor wants them (blue, green, red, unused),
/// and their size at the end.
pub fn render(path: &Path, screen: Size, out: &mut impl Write) -> Result<(), Error> {
    let picture = decode(path)?;
    let (part, size) = cover((picture.width(), picture.height()), screen);
    let mut scaled = Image::new(size.0, size.1, PixelType::U8x3);
    let options = ResizeOptions::new()
        .crop(part.0, part.1, part.2, part.3)
        .use_alpha(false)
        .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3));
    Resizer::new().resize(&picture, &mut scaled, &options)?;
    drop(picture);

    let mut out = BufWriter::with_capacity(1 << 16, out);
    for [red, green, blue] in scaled.buffer().as_chunks::<3>().0 {
        out.write_all(&[*blue, *green, *red, 0xff])?;
    }
    out.write_all(&size.0.to_le_bytes())?;
    out.write_all(&size.1.to_le_bytes())?;
    out.flush()?;
    Ok(())
}

/// The size of the pixels in a file that `render` wrote.
pub fn size_of(file: &mut File) -> io::Result<Size> {
    let bad = || io::Error::other("the picture is incomplete");
    let length = file.metadata()?.len();
    let pixels = length.checked_sub(TRAILER as u64).ok_or_else(bad)?;
    file.seek(SeekFrom::Start(pixels))?;
    let mut trailer = [0; TRAILER];
    file.read_exact(&mut trailer)?;
    let [a, b, c, d, e, f, g, h] = trailer;
    let size = (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]));
    let is_whole = u64::from(size.0) * u64::from(size.1) * 4 == pixels;
    if is_whole && pixels > 0 && i32::try_from(pixels).is_ok() { Ok(size) } else { Err(bad()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_cut_and_scaled_to_the_screen() {
        // Taller than the screen: the top and the bottom go.
        let (part, size) = cover((5120, 3414), (3456, 2234));
        assert_eq!(size, (3456, 2234));
        assert_eq!((part.0, part.2), (0.0, 5120.0));
        assert!((part.3 - 5120.0 * 2234.0 / 3456.0).abs() < 1e-6);
        assert!((part.1 * 2.0 + part.3 - 3414.0).abs() < 1e-6);
    }

    #[test]
    fn a_small_picture_keeps_its_size() {
        assert_eq!(cover((1920, 1080), (3456, 2234)).1, (1671, 1080));
        assert_eq!(cover((100, 100), (100, 100)).1, (100, 100));
        assert_eq!(cover((1, 1), (3456, 2234)).1, (1, 1));
        // Wide enough but not tall enough.
        assert_eq!(cover((4000, 1000), (2000, 2000)).1, (1000, 1000));
    }

    #[test]
    fn the_part_never_leaves_the_picture() {
        for picture in [(1, 5000), (5000, 1), (333, 777), (3456, 2234), (10456, 3455)] {
            for screen in [(1366, 768), (3456, 2234), (1080, 1920), (1, 1)] {
                let ((x, y, width, height), size) = cover(picture, screen);
                assert!(x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0, "{picture:?} {screen:?}");
                assert!(x + width <= f64::from(picture.0) + 1e-6, "{picture:?} {screen:?}");
                assert!(y + height <= f64::from(picture.1) + 1e-6, "{picture:?} {screen:?}");
                assert!(size.0 <= screen.0 && size.1 <= screen.1, "{picture:?} {screen:?}");
            }
        }
    }

    fn rendered(picture: DynamicImage, screen: Size) -> (Vec<u8>, Size) {
        let name =
            format!("light-wallpaper-test-{}-{:?}.png", std::process::id(), std::thread::current().id());
        let path = std::env::temp_dir().join(name);
        picture.save(&path).unwrap();
        let mut bytes = Vec::new();
        let result = render(&path, screen, &mut bytes);
        let mut file = File::create_new(path.with_extension("raw")).unwrap();
        file.write_all(&bytes).unwrap();
        let mut file = File::open(path.with_extension("raw")).unwrap();
        let size = size_of(&mut file);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(path.with_extension("raw")).unwrap();
        result.unwrap();
        bytes.truncate(bytes.len() - TRAILER);
        (bytes, size.unwrap())
    }

    #[test]
    fn pixels_are_blue_green_red() {
        let picture = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 100, 50]));
        let (bytes, size) = rendered(picture.into(), (4, 2));
        assert_eq!(size, (4, 2));
        assert_eq!(bytes, [50, 100, 200, 255].repeat(8));
    }

    #[test]
    fn what_shines_through_is_black() {
        let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 0]));
        assert_eq!(rendered(picture.into(), (4, 4)).0, [0, 0, 0, 255].repeat(16));
    }

    #[test]
    fn the_middle_is_shown() {
        // Three stripes; a square screen shows only the one in the middle.
        let picture = image::RgbImage::from_fn(30, 10, |x, _| match x / 10 {
            1 => image::Rgb([0, 255, 0]),
            _ => image::Rgb([255, 0, 0]),
        });
        let (bytes, size) = rendered(picture.into(), (10, 10));
        assert_eq!(size, (10, 10));
        let middle = (5 * 10 + 5) * 4;
        assert_eq!(bytes[middle..middle + 4], [0, 255, 0, 255]);
    }

    #[test]
    fn an_incomplete_file_is_refused() {
        let path = std::env::temp_dir().join(format!("light-wallpaper-short-{}", std::process::id()));
        for bytes in [&[][..], &[1, 2, 3], &[0; 8], &[0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(size_of(&mut File::open(&path).unwrap()).is_err(), "{bytes:?}");
        }
        std::fs::remove_file(&path).unwrap();
    }
}
