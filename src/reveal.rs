//! The slanted cut that opens from the middle and shows the new wallpaper.
//!
//! The new picture lies over the old one, clear at first. Every frame only fills
//! in what the cut has opened since the last one, so nothing is drawn twice.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

use crate::picture::Size;

/// How far the cut leans to the side, for every pixel down.
const SLANT: f64 = -0.18;
/// The compositor is told what changed in this many steps down the screen.
const STEPS: u32 = 16;

/// Left, top, width and height in pixels.
pub type Area = (i32, i32, i32, i32);

pub struct Cut {
    size: Size,
    /// How far the cut has opened to each side of its middle, in pixels.
    open: Option<f64>,
}

/// Fast at first, then slower, as in the shell.
fn ease(time: f64) -> f64 {
    1.0 - (1.0 - time.clamp(0.0, 1.0)).powi(3)
}

impl Cut {
    pub fn new(size: Size) -> Cut {
        Cut { size, open: None }
    }

    fn middle(&self, row: u32) -> f64 {
        let (width, height) = (f64::from(self.size.0), f64::from(self.size.1));
        width / 2.0 + SLANT * (f64::from(row) + 0.5 - height / 2.0)
    }

    /// The columns of a row that change when the cut opens from `before` to
    /// `now`: one part on each side, or a single one at the start.
    fn columns(&self, row: u32, before: Option<f64>, now: f64) -> [(u32, u32); 2] {
        let middle = self.middle(row);
        // Whole columns, with the ones that the edge runs through.
        let column = |at: f64| at.clamp(0.0, f64::from(self.size.0)) as u32;
        let (left, right) = (column((middle - now).floor()), column((middle + now).ceil()));
        match before {
            Some(before) if before > 0.0 => {
                let (old_left, old_right) =
                    (column((middle - before).ceil()), column((middle + before).floor()));
                if old_left < old_right {
                    return [(left, old_left), (old_right, right)];
                }
                [(left, right), (0, 0)]
            }
            _ => [(left, right), (0, 0)],
        }
    }

    /// Fills in what opened by `time` (0 to 1), and tells where.
    pub fn open(&mut self, time: f64, picture: &File, sheet: &File) -> io::Result<Vec<Area>> {
        let (width, height) = (f64::from(self.size.0), f64::from(self.size.1));
        let now = (width / 2.0 + SLANT.abs() * height / 2.0 + 4.0) * ease(time);
        let stride = u64::from(self.size.0) * 4;
        let mut bytes = vec![0; stride as usize];
        let mut areas = Vec::new();
        let step = self.size.1.div_ceil(STEPS).max(1);
        for top in (0..self.size.1).step_by(step as usize) {
            let bottom = (top + step).min(self.size.1);
            let mut changed = [(u32::MAX, 0); 2];
            for row in top..bottom {
                let middle = self.middle(row);
                for (side, (from, to)) in self.columns(row, self.open, now).into_iter().enumerate() {
                    if from >= to {
                        continue;
                    }
                    changed[side] = (changed[side].0.min(from), changed[side].1.max(to));
                    let place = u64::from(row) * stride + u64::from(from) * 4;
                    let part = &mut bytes[..(to - from) as usize * 4];
                    picture.read_exact_at(part, place)?;
                    // Only the outermost columns are partly open. An edge moves
                    // less than one column per row, so it crosses two at most.
                    let (first, last) = (to.min(from + 2), to.saturating_sub(2).max(from + 2));
                    for column in (from..first).chain(last..to) {
                        let start = f64::from(column).max(middle - now);
                        let share = (f64::from(column + 1).min(middle + now) - start).clamp(0.0, 1.0);
                        for byte in &mut part[(column - from) as usize * 4..][..4] {
                            *byte = (f64::from(*byte) * share).round() as u8;
                        }
                    }
                    sheet.write_all_at(part, place)?;
                }
            }
            areas.extend(
                changed
                    .into_iter()
                    .filter(|(from, to)| from < to)
                    .map(|(from, to)| (from as i32, top as i32, (to - from) as i32, (bottom - top) as i32)),
            );
        }
        self.open = Some(now);
        Ok(areas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::{MemfdFlags, memfd_create};

    const SIZE: Size = (300, 200);

    fn picture() -> File {
        let pixels = (0..SIZE.0 * SIZE.1).flat_map(|at| [at as u8, (at >> 8) as u8, 77, 255]);
        file(&pixels.collect::<Vec<u8>>())
    }

    fn file(bytes: &[u8]) -> File {
        let file = File::from(memfd_create("test", MemfdFlags::CLOEXEC).unwrap());
        file.write_all_at(bytes, 0).unwrap();
        file
    }

    fn sheet() -> File {
        let sheet = File::from(memfd_create("test", MemfdFlags::CLOEXEC).unwrap());
        sheet.set_len(u64::from(SIZE.0 * SIZE.1 * 4)).unwrap();
        sheet
    }

    fn pixels(sheet: &File) -> Vec<u8> {
        let mut bytes = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
        sheet.read_exact_at(&mut bytes, 0).unwrap();
        bytes
    }

    #[test]
    fn step_by_step_or_at_once_gives_the_same() {
        let picture = picture();
        let (steps, once) = (sheet(), sheet());
        let mut cut = Cut::new(SIZE);
        for time in [0.0, 0.001, 0.01, 0.1, 0.15, 0.4] {
            cut.open(time, &picture, &steps).unwrap();
        }
        Cut::new(SIZE).open(0.4, &picture, &once).unwrap();
        assert!(pixels(&steps) == pixels(&once));
    }

    #[test]
    fn it_ends_with_the_whole_picture() {
        let picture = picture();
        let sheet = sheet();
        let mut cut = Cut::new(SIZE);
        for time in [0.0, 0.3, 0.3, 0.6, 1.0] {
            cut.open(time, &picture, &sheet).unwrap();
        }
        assert!(pixels(&sheet) == pixels(&picture));
        assert_eq!(cut.open(1.0, &picture, &sheet).unwrap(), []);
    }

    #[test]
    fn nothing_changes_outside_the_areas() {
        let picture = picture();
        let sheet = sheet();
        let mut cut = Cut::new(SIZE);
        let mut before = pixels(&sheet);
        for time in [0.0, 0.05, 0.2, 0.5, 0.9, 1.0] {
            let areas = cut.open(time, &picture, &sheet).unwrap();
            let after = pixels(&sheet);
            for (at, (old, new)) in before.chunks(4).zip(after.chunks(4)).enumerate() {
                let (x, y) = ((at as u32 % SIZE.0) as i32, (at as u32 / SIZE.0) as i32);
                let is_inside = areas.iter().any(|(left, top, width, height)| {
                    x >= *left && x < left + width && y >= *top && y < top + height
                });
                assert!(old == new || is_inside, "{x} {y} at {time}");
            }
            before = after;
        }
    }

    #[test]
    fn it_leans_and_keeps_to_the_middle() {
        let picture = file(&vec![255; (SIZE.0 * SIZE.1 * 4) as usize]);
        let sheet = sheet();
        Cut::new(SIZE).open(0.05, &picture, &sheet).unwrap();
        let pixels = pixels(&sheet);
        let middle_of = |row: u32| {
            let line = &pixels[(row * SIZE.0 * 4) as usize..][..SIZE.0 as usize * 4];
            let open: Vec<usize> = (0..SIZE.0 as usize).filter(|x| line[x * 4 + 3] == 255).collect();
            (open[0] + open[open.len() - 1]) as f64 / 2.0 + 0.5
        };
        assert!((middle_of(0) - (150.0 + 0.18 * 100.0)).abs() < 1.0);
        assert!((middle_of(199) - (150.0 - 0.18 * 100.0)).abs() < 1.0);
    }

    #[test]
    fn tiny_pictures_work_too() {
        for size in [(1, 1), (1, 40), (40, 1), (3, 2)] {
            let expected = vec![9; (size.0 * size.1 * 4) as usize];
            let picture = file(&expected);
            let sheet = File::from(memfd_create("test", MemfdFlags::CLOEXEC).unwrap());
            sheet.set_len(expected.len() as u64).unwrap();
            let mut cut = Cut::new(size);
            for time in [0.0, 0.1, 1.0] {
                cut.open(time, &picture, &sheet).unwrap();
            }
            let mut bytes = vec![0; expected.len()];
            sheet.read_exact_at(&mut bytes, 0).unwrap();
            assert_eq!(bytes, expected, "{size:?}");
        }
    }
}
