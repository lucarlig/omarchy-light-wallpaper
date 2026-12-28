//! What lies over the picture: surfaces that move and end with the one below.

use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_compositor, wl_shm, wl_subcompositor, wl_subsurface, wl_surface};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

use crate::picture::Size;
use crate::pixels::Pixels;
use crate::screens::State;

/// What it takes to make a surface.
pub struct Makers {
    pub compositor: wl_compositor::WlCompositor,
    pub subcompositor: wl_subcompositor::WlSubcompositor,
    pub viewporter: WpViewporter,
}

pub struct Over {
    pub surface: wl_surface::WlSurface,
    pub subsurface: wl_subsurface::WlSubsurface,
    viewport: WpViewport,
}

impl Over {
    /// On top of all that is over `below` already. Shows with its next commit.
    pub fn new(
        makers: &Makers,
        below: &wl_surface::WlSurface,
        size: Size,
        queue: &QueueHandle<State>,
    ) -> Over {
        let surface = makers.compositor.create_surface(queue, ());
        // Clicks go to the surface below.
        let nowhere = makers.compositor.create_region(queue, ());
        surface.set_input_region(Some(&nowhere));
        nowhere.destroy();
        let subsurface = makers.subcompositor.get_subsurface(&surface, below, queue, ());
        let viewport = makers.viewporter.get_viewport(&surface, queue, ());
        viewport.set_destination(size.0 as i32, size.1 as i32);
        Over { surface, subsurface, viewport }
    }

    pub fn destroy(self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

/// The four sides of a frame: left, top, width and height. They do not lie over each
/// other, which would show in a color that shines through.
fn sides(size: Size, width: u32) -> impl Iterator<Item = (u32, u32, u32, u32)> {
    let (across, down) = (width.min(size.0.div_ceil(2)), width.min(size.1.div_ceil(2)));
    let (right, bottom) = (size.0 - across, size.1 - down);
    let between = bottom.saturating_sub(down);
    [
        (0, 0, size.0, down),
        (0, down.max(bottom), size.0, bottom.min(down)),
        (0, down, across, between),
        (across.max(right), down, right.min(across), between),
    ]
    .into_iter()
    .filter(|(_, _, width, height)| *width > 0 && *height > 0)
}

/// Draws a frame of one color on the edges of `below`.
pub fn frame(
    makers: &Makers,
    below: &wl_surface::WlSurface,
    (size, width): (Size, u32),
    dot: &Pixels,
    shm: &wl_shm::WlShm,
    queue: &QueueHandle<State>,
) -> Vec<Over> {
    sides(size, width)
        .map(|(left, top, width, height)| {
            let edge = Over::new(makers, below, (width, height), queue);
            edge.subsurface.set_position(left as i32, top as i32);
            edge.surface.attach(Some(&dot.buffer(shm, queue)), 0, 0);
            edge.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            edge.surface.commit();
            edge
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_cover_the_edges_once() {
        for (size, width) in [
            ((40, 30), 4),
            ((40, 30), 0),
            ((40, 30), 15),
            ((40, 30), 99),
            ((7, 5), 3),
            ((1, 1), 1),
            ((2, 9), 1),
        ] {
            let mut covered = vec![0; (size.0 * size.1) as usize];
            for (left, top, across, down) in sides(size, width) {
                for y in top..top + down {
                    for x in left..left + across {
                        covered[(y * size.0 + x) as usize] += 1;
                    }
                }
            }
            for (at, times) in covered.into_iter().enumerate() {
                let (x, y) = (at as u32 % size.0, at as u32 / size.0);
                let edge = x.min(size.0 - 1 - x).min(y).min(size.1 - 1 - y);
                assert_eq!(times, u32::from(edge < width), "{x} {y} of {size:?} with {width}");
            }
        }
    }
}
