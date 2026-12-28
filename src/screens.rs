//! One surface behind the windows of every screen.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{SendFlags, send};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::clicks::Clicks;
use crate::over::{self, Makers, Over};
use crate::picture::Size;
use crate::pixels::{Pixels, Sheet};
use crate::requests::{Border, Input, Line, Request};
use crate::reveal::Cut;

type Error = Box<dyn std::error::Error>;

/// The name the shell's own wallpaper has, so that window rules fit both.
const NAMESPACE: &str = "omarchy-background";
/// Scales are counted in parts of this.
const WHOLE: u32 = 120;
/// Stands for the request on a surface that shows one color.
const PLAIN: u64 = 0;
const BLACK: [u8; 4] = [0, 0, 0, 0xff];
const CLEAR: [u8; 4] = [0; 4];

#[expect(clippy::struct_field_names, reason = "the name that Wayland has for it")]
struct Surface {
    surface: wl_surface::WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
    /// In the units of the compositor; known after its first answer.
    size: Option<Size>,
    /// Known when the compositor can tell scales such as 1.5.
    scale: Option<u32>,
    /// The request and the size in pixels that are on it.
    shown: Option<(u64, Size)>,
    /// The next picture, over this one while it is being revealed.
    overlay: Option<Overlay>,
    /// The sides of the frame, over that, and what they were made for.
    sides: Vec<Over>,
    framed: Option<(Size, Border)>,
}

struct Overlay {
    over: Over,
    sheet: Sheet,
    buffer: wl_buffer::WlBuffer,
    cut: Cut,
    /// The size of the screen it was made for.
    pixels: Size,
    /// The compositor has read the sheet, so it may change again.
    is_free: bool,
    /// The compositor wants the next frame.
    is_due: bool,
}

impl Overlay {
    fn destroy(self) {
        self.over.destroy();
        self.buffer.destroy();
    }

    /// Opens the cut some more.
    fn step(
        &mut self,
        time: f64,
        picture: &Pixels,
        screen: u32,
        queue: &QueueHandle<State>,
    ) -> io::Result<()> {
        let areas = self.cut.open(time, picture.file(), self.sheet.file())?;
        self.is_due = false;
        let surface = &self.over.surface;
        surface.frame(queue, Frame(screen));
        if !areas.is_empty() {
            self.is_free = false;
            surface.attach(Some(&self.buffer), 0, 0);
            for (left, top, width, height) in areas {
                surface.damage_buffer(left, top, width, height);
            }
        }
        surface.commit();
        Ok(())
    }
}

/// A change that is moving.
struct Reveal {
    id: u64,
    start: Instant,
    time: Duration,
    /// The new picture for every size of screen.
    pictures: HashMap<Size, Pixels>,
}

impl Reveal {
    /// It ends by then even when the compositor asks for no more frames, as it
    /// does for a screen that is off.
    fn deadline(&self) -> Instant {
        self.start + self.time + Duration::from_millis(250)
    }
}

impl Surface {
    fn destroy(self) {
        if let Some(overlay) = self.overlay {
            overlay.destroy();
        }
        self.sides.into_iter().for_each(Over::destroy);
        if let Some(fractional) = self.fractional {
            fractional.destroy();
        }
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
    }

    fn show(
        &mut self,
        id: u64,
        size: Size,
        pixels: Size,
        picture: &Pixels,
        shm: &wl_shm::WlShm,
        queue: &QueueHandle<State>,
    ) {
        self.surface.attach(Some(&picture.buffer(shm, queue)), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.viewport.set_destination(size.0 as i32, size.1 as i32);
        self.surface.commit();
        self.shown = Some((id, pixels));
    }
}

struct Screen {
    output: wl_output::WlOutput,
    /// Whole numbers only, rounded up.
    scale: u32,
    surface: Option<Surface>,
    /// Clear, over what something else draws. It has the frame and takes the clicks.
    cover: Option<Surface>,
}

impl Screen {
    fn surfaces(&mut self) -> impl Iterator<Item = &mut Surface> {
        self.surface.iter_mut().chain(&mut self.cover)
    }

    fn pixels(&self) -> Option<Size> {
        let surface = self.surface.as_ref().or(self.cover.as_ref())?;
        let scale = surface.scale.unwrap_or(self.scale * WHOLE);
        surface.size.map(|size| in_pixels(size, scale))
    }
}

fn in_pixels(size: Size, scale: u32) -> Size {
    let pixels = |length: u32| (u64::from(length) * u64::from(scale)).div_ceil(u64::from(WHOLE)) as u32;
    (pixels(size.0), pixels(size.1))
}

/// Why the compositor was asked to say when it has come this far.
enum Mark {
    /// More may follow at once, such as the scale after the size.
    Settled,
    Drawn(u64),
}

/// The next frame of the overlay on a screen.
struct Frame(u32);

/// What a buffer is for.
pub enum Use {
    /// A whole picture, handed over once.
    Picture,
    /// The sheet of the overlay on a screen, handed over for every frame.
    Sheet(u32),
}

pub struct State {
    makers: Makers,
    shm: wl_shm::WlShm,
    layer_shell: ZwlrLayerShellV1,
    fractional: Option<WpFractionalScaleManagerV1>,
    cursors: Option<WpCursorShapeManagerV1>,
    pointer: Option<(wl_pointer::WlPointer, Option<WpCursorShapeDeviceV1>)>,
    at: (f64, f64),
    clicks: Clicks,
    screens: HashMap<u32, Screen>,
    wanted: Option<Request>,
    /// The last one that could be read. It stays when the next one cannot.
    good: Option<Request>,
    /// There is none, so the desktop is black.
    is_blank: bool,
    /// Something else draws the wallpaper, or nothing yet.
    is_hidden: bool,
    border: Border,
    reveal: Option<Reveal>,
    /// The request that has been revealed; it moves only once.
    revealed: Option<u64>,
    /// A picture that will be wanted soon, for the sizes it was drawn for.
    prepared: Option<(String, HashMap<Size, Pixels>)>,
    /// The request that the shell has been told about.
    answered: Option<u64>,
    is_settling: bool,
    /// To the shell.
    socket: UnixStream,
    /// What went wrong while an event was handled. It ends the thread.
    error: Option<Error>,
}

/// Not `write`, which would end the whole shell if it closed the socket just now.
fn say(socket: &UnixStream, line: &str) -> io::Result<()> {
    let line = format!("{line}\n");
    let mut rest = line.as_bytes();
    while !rest.is_empty() {
        match send(socket, rest, SendFlags::NOSIGNAL) {
            Ok(length) => rest = &rest[length..],
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

impl State {
    /// The shell or the compositor has gone, so there is nothing left to do.
    fn stop_on_error(&mut self, result: Result<(), Error>) {
        if let Err(error) = result {
            self.error.get_or_insert(error);
        }
    }

    fn add_screen(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        version: u32,
        queue: &QueueHandle<State>,
    ) {
        let output = registry.bind(name, version.min(4), queue, name);
        self.screens.insert(name, Screen { output, scale: 1, surface: None, cover: None });
        self.add_surface(name, queue);
    }

    /// Adds the surface that a screen has to have now, unless it is there.
    fn add_surface(&mut self, name: u32, queue: &QueueHandle<State>) {
        let Some(screen) = self.screens.get_mut(&name) else {
            return;
        };
        let (place, kind) = if self.is_hidden {
            (&mut screen.cover, Layer::Bottom)
        } else {
            (&mut screen.surface, Layer::Background)
        };
        if place.is_some() {
            return;
        }
        let surface = self.makers.compositor.create_surface(queue, ());
        let layer = self.layer_shell.get_layer_surface(
            &surface,
            Some(&screen.output),
            kind,
            NAMESPACE.into(),
            queue,
            name,
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        // Under the bar too.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let viewport = self.makers.viewporter.get_viewport(&surface, queue, ());
        let fractional =
            self.fractional.as_ref().map(|manager| manager.get_fractional_scale(&surface, queue, name));
        surface.commit();
        *place = Some(Surface {
            surface,
            layer,
            viewport,
            fractional,
            size: None,
            scale: None,
            shown: None,
            overlay: None,
            sides: Vec::new(),
            framed: None,
        });
    }

    fn remove_screen(&mut self, name: u32) {
        if let Some(screen) = self.screens.remove(&name) {
            screen.surface.into_iter().chain(screen.cover).for_each(Surface::destroy);
            if screen.output.version() >= 3 {
                screen.output.release();
            }
        }
    }

    /// Takes the pictures away, and puts something clear over the video instead.
    fn hide(&mut self, queue: &QueueHandle<State>) {
        self.wanted = None;
        self.good = None;
        self.is_blank = false;
        self.reveal = None;
        self.is_hidden = true;
        for screen in self.screens.values_mut() {
            if let Some(surface) = screen.surface.take() {
                surface.destroy();
            }
        }
        self.add_surfaces(queue);
    }

    fn want(&mut self, request: Request, queue: &QueueHandle<State>) {
        self.wanted = Some(request);
        self.is_blank = false;
        if self.is_hidden {
            // What is clear stays until the picture is there.
            self.is_hidden = false;
            self.add_surfaces(queue);
        }
    }

    fn add_surfaces(&mut self, queue: &QueueHandle<State>) {
        let names: Vec<u32> = self.screens.keys().copied().collect();
        for name in names {
            self.add_surface(name, queue);
        }
    }

    fn overlay(&mut self, name: u32) -> Option<&mut Overlay> {
        self.screens.get_mut(&name)?.surface.as_mut()?.overlay.as_mut()
    }

    /// Something changed. Draws once the compositor has nothing more to say.
    fn settle(&mut self, connection: &Connection, queue: &QueueHandle<State>) {
        if !self.is_settling {
            self.is_settling = true;
            connection.display().sync(queue, Mark::Settled);
        }
    }

    /// Puts the frame on the surfaces that do not have it like this yet.
    fn draw_frame(&mut self, queue: &QueueHandle<State>) -> io::Result<()> {
        for surface in self.screens.values_mut().flat_map(Screen::surfaces) {
            let Some(size) = surface.size.filter(|size| surface.framed != Some((*size, self.border))) else {
                continue;
            };
            surface.framed = Some((size, self.border));
            surface.sides.drain(..).for_each(Over::destroy);
            let dot = Pixels::dot(self.border.color)?;
            let edges = (size, self.border.width);
            surface.sides = over::frame(&self.makers, &surface.surface, edges, &dot, &self.shm, queue);
            // Without a picture yet, the frame comes together with it.
            if surface.shown.is_some() {
                surface.surface.commit();
            }
        }
        Ok(())
    }

    /// Fills the surfaces that have no picture to show.
    fn draw_plain(&mut self, queue: &QueueHandle<State>) -> io::Result<()> {
        for screen in self.screens.values_mut() {
            let Some(pixels) = screen.pixels() else {
                continue;
            };
            let blank = screen.surface.iter_mut().filter(|_| self.is_blank).map(|surface| (surface, BLACK));
            for (surface, color) in blank.chain(screen.cover.iter_mut().map(|surface| (surface, CLEAR))) {
                if let Some(size) = surface.size.filter(|_| surface.shown != Some((PLAIN, pixels))) {
                    surface.show(PLAIN, size, pixels, &Pixels::dot(color)?, &self.shm, queue);
                }
            }
        }
        Ok(())
    }

    /// The picture on the screens stays. The shell may know another one.
    fn fail(
        &mut self,
        id: u64,
        reason: &str,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) -> io::Result<()> {
        // When that one is gone too, by the time a screen changes, there is none left.
        self.wanted = self.good.take().filter(|good| good.id != id);
        self.is_blank = self.wanted.is_none();
        self.settle(connection, queue);
        say(&self.socket, &format!("failed {id} {}", reason.replace('\n', " ")))
    }

    fn draw(&mut self, connection: &Connection, queue: &QueueHandle<State>) -> Result<(), Error> {
        self.draw_frame(queue)?;
        self.draw_plain(queue)?;
        // The compositor gets the files before they are closed.
        connection.flush()?;
        let Some(request) = self.wanted.clone() else {
            self.prepare();
            return Ok(());
        };
        let (id, path) = (request.id, &request.path);
        if self.reveal.is_some() {
            let is_same = self.reveal.as_ref().is_some_and(|reveal| reveal.id == id);
            let fits = |screen: &Screen| {
                let pixels = screen.pixels();
                pixels.is_none()
                    || screen.surface.as_ref().is_some_and(|surface| {
                        surface.shown.is_some_and(|(shown, size)| shown == id && Some(size) == pixels)
                            || surface.overlay.as_ref().is_some_and(|overlay| Some(overlay.pixels) == pixels)
                    })
            };
            if is_same && self.screens.values().all(fits) {
                return Ok(());
            }
            // Another picture is wanted, or a screen changed.
            self.end_reveal(queue);
        }
        let time = request.reveal.filter(|_| self.revealed != Some(id));

        // Screens of the same size share the pixels.
        let mut drawn: HashMap<Size, Pixels> = HashMap::new();
        if self.prepared.as_ref().is_some_and(|(prepared, _)| prepared == path) {
            drawn = self.prepared.take().map_or_else(HashMap::new, |(_, pictures)| pictures);
        }
        let mut moving = Vec::new();
        for (name, screen) in &mut self.screens {
            let Some(pixels) = screen.pixels() else {
                continue;
            };
            let Some(surface) = &mut screen.surface else {
                continue;
            };
            let Some(size) = surface.size.filter(|_| surface.shown != Some((id, pixels))) else {
                continue;
            };
            let picture = match drawn.entry(pixels) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => match Pixels::render(path, pixels) {
                    Ok(picture) => entry.insert(picture),
                    Err(error) => return Ok(self.fail(id, &error.to_string(), connection, queue)?),
                },
            };
            if time.is_some() && surface.shown.is_some() {
                moving.push((*name, size, pixels));
            } else {
                surface.show(id, size, pixels, picture, &self.shm, queue);
            }
        }
        self.good = Some(request);
        if let Some(time) = time.filter(|_| !moving.is_empty()) {
            self.start_reveal(id, time, &moving, drawn, queue)?;
        }
        // The compositor gets the files before they are closed here.
        connection.flush()?;
        self.answer(connection, queue);
        self.prepare();
        Ok(())
    }

    /// Once the picture is on every screen, tells the shell and uncovers it.
    fn answer(&mut self, connection: &Connection, queue: &QueueHandle<State>) {
        let Some(id) = self.wanted.as_ref().map(|request| request.id) else {
            return;
        };
        let is_everywhere = self.screens.values().all(|screen| {
            screen.surface.as_ref().is_none_or(|surface| surface.shown.is_some_and(|(shown, _)| shown == id))
        });
        if is_everywhere && self.answered != Some(id) {
            self.answered = Some(id);
            for cover in self.screens.values_mut().filter_map(|screen| screen.cover.take()) {
                cover.destroy();
            }
            connection.display().sync(queue, Mark::Drawn(id));
        }
    }

    /// Draws the picture that will be wanted soon, unless something moves.
    fn prepare(&mut self) {
        if self.reveal.is_some() {
            return;
        }
        let Some((path, pictures)) = &mut self.prepared else {
            return;
        };
        for pixels in self.screens.values().filter_map(Screen::pixels) {
            if let Entry::Vacant(entry) = pictures.entry(pixels) {
                match Pixels::render(path, pixels) {
                    Ok(picture) => entry.insert(picture),
                    // The request itself will tell what is wrong with it.
                    Err(_) => return self.prepared = None,
                };
            }
        }
    }

    fn start_reveal(
        &mut self,
        id: u64,
        time: Duration,
        moving: &[(u32, Size, Size)],
        pictures: HashMap<Size, Pixels>,
        queue: &QueueHandle<State>,
    ) -> Result<(), Error> {
        self.revealed = Some(id);
        for (name, size, pixels) in moving {
            let Some(below) = self.screens.get_mut(name).and_then(|screen| screen.surface.as_mut()) else {
                continue;
            };
            let Some(picture) = pictures.get(pixels) else {
                continue;
            };
            let over = Over::new(&self.makers, &below.surface, *size, queue);
            over.subsurface.set_desync();
            if let Some(side) = below.sides.first() {
                over.subsurface.place_below(&side.surface);
            }
            let sheet = Sheet::new(picture.size())?;
            let buffer = sheet.buffer(&self.shm, *name, queue);
            let cut = Cut::new(picture.size());
            let mut overlay =
                Overlay { over, sheet, buffer, cut, pixels: *pixels, is_free: true, is_due: true };
            overlay.step(0.0, picture, *name, queue)?;
            // A new subsurface shows with the next commit of the one below.
            below.surface.commit();
            below.overlay = Some(overlay);
        }
        self.reveal = Some(Reveal { id, start: Instant::now(), time, pictures });
        say(&self.socket, &format!("started {id}"))?;
        Ok(())
    }

    /// The next frame on one screen, if the compositor is ready for it.
    fn step(&mut self, name: u32, connection: &Connection, queue: &QueueHandle<State>) -> Result<(), Error> {
        let Some(reveal) = &self.reveal else {
            return Ok(());
        };
        let time = reveal.start.elapsed().as_secs_f64() / reveal.time.as_secs_f64();
        if time >= 1.0 {
            // All screens end together.
            self.end_reveal(queue);
            return self.draw(connection, queue);
        }
        let overlay = self
            .screens
            .get_mut(&name)
            .and_then(|screen| screen.surface.as_mut())
            .and_then(|surface| surface.overlay.as_mut())
            .filter(|overlay| overlay.is_free && overlay.is_due);
        if let Some(overlay) = overlay
            && let Some(picture) = reveal.pictures.get(&overlay.pixels)
        {
            overlay.step(time, picture, name, queue)?;
        }
        Ok(())
    }

    /// Puts the whole picture below and takes the overlays away.
    fn end_reveal(&mut self, queue: &QueueHandle<State>) {
        let Some(reveal) = self.reveal.take() else {
            return;
        };
        for screen in self.screens.values_mut() {
            let pixels = screen.pixels();
            let Some(surface) = &mut screen.surface else {
                continue;
            };
            let Some(overlay) = surface.overlay.take() else {
                continue;
            };
            if let Some(size) = surface.size
                && Some(overlay.pixels) == pixels
                && let Some(picture) = reveal.pictures.get(&overlay.pixels)
            {
                surface.show(reveal.id, size, overlay.pixels, picture, &self.shm, queue);
            }
            overlay.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut State,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        queue: &QueueHandle<State>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version }
                if interface == wl_output::WlOutput::interface().name =>
            {
                state.add_screen(registry, name, version, queue);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_screen(name),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut State,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        name: &u32,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        if let wl_output::Event::Scale { factor } = event
            && let Some(screen) = state.screens.get_mut(name)
        {
            screen.scale = u32::try_from(factor).unwrap_or(1).max(1);
            state.settle(connection, queue);
        }
    }
}

// The answer for a surface that was replaced meanwhile can still be on its way.
// The new one has to wait for its own.
impl Dispatch<ZwlrLayerSurfaceV1, u32> for State {
    fn event(
        state: &mut State,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        name: &u32,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        let Some(screen) = state.screens.get_mut(name) else { return };
        let Some(surface) = screen.surfaces().find(|surface| surface.layer == *layer) else { return };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                surface.size = (width > 0 && height > 0).then_some((width, height));
                state.settle(connection, queue);
            }
            // The compositor took it down, for one because the screen is going.
            zwlr_layer_surface_v1::Event::Closed => {
                let is_closed = |surface: &mut Surface| surface.layer == *layer;
                let closed = screen.surface.take_if(is_closed).or_else(|| screen.cover.take_if(is_closed));
                if let Some(surface) = closed {
                    surface.destroy();
                    connection.display().sync(queue, Reopen(*name));
                }
            }
            _ => {}
        }
    }
}

/// Puts the surface of a screen back, if the screen is still there by then.
struct Reopen(u32);

impl Dispatch<wl_callback::WlCallback, Reopen> for State {
    fn event(
        state: &mut State,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        screen: &Reopen,
        _: &Connection,
        queue: &QueueHandle<State>,
    ) {
        state.add_surface(screen.0, queue);
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for State {
    fn event(
        state: &mut State,
        fractional: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        name: &u32,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(surface) = state.screens.get_mut(name).and_then(|screen| {
                screen.surfaces().find(|surface| surface.fractional.as_ref() == Some(fractional))
            })
        {
            surface.scale = Some(scale.max(1));
            state.settle(connection, queue);
        }
    }
}

impl Dispatch<wl_callback::WlCallback, Mark> for State {
    fn event(
        state: &mut State,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        mark: &Mark,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        let result = match mark {
            Mark::Settled => {
                state.is_settling = false;
                state.draw(connection, queue)
            }
            Mark::Drawn(id) => say(&state.socket, &format!("ready {id}")).map_err(Error::from),
        };
        state.stop_on_error(result);
    }
}

impl Dispatch<wl_callback::WlCallback, Frame> for State {
    fn event(
        state: &mut State,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        frame: &Frame,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        if let Some(overlay) = state.overlay(frame.0) {
            overlay.is_due = true;
            let result = state.step(frame.0, connection, queue);
            state.stop_on_error(result);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Use> for State {
    fn event(
        state: &mut State,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        purpose: &Use,
        connection: &Connection,
        queue: &QueueHandle<State>,
    ) {
        let wl_buffer::Event::Release = event else { return };
        match purpose {
            // The compositor has its own copy now, so nobody needs these pixels.
            Use::Picture => buffer.destroy(),
            Use::Sheet(name) => {
                if let Some(overlay) = state.overlay(*name).filter(|overlay| overlay.buffer == *buffer) {
                    overlay.is_free = true;
                    let result = state.step(*name, connection, queue);
                    state.stop_on_error(result);
                }
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut State,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<State>,
    ) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event else {
            return;
        };
        let has_pointer = capabilities.contains(wl_seat::Capability::Pointer);
        if has_pointer && state.pointer.is_none() {
            let pointer = seat.get_pointer(queue, ());
            let cursor = state.cursors.as_ref().map(|cursors| cursors.get_pointer(&pointer, queue, ()));
            state.pointer = Some((pointer, cursor));
        } else if !has_pointer && let Some((pointer, cursor)) = state.pointer.take() {
            if let Some(cursor) = cursor {
                cursor.destroy();
            }
            if pointer.version() >= 3 {
                pointer.release();
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut State,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match event {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
                state.at = (surface_x, surface_y);
                state.clicks.forget();
                if let Some((_, Some(cursor))) = &state.pointer {
                    cursor.set_shape(serial, Shape::Default);
                }
            }
            wl_pointer::Event::Leave { .. } => state.clicks.forget(),
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => state.at = (surface_x, surface_y),
            wl_pointer::Event::Button {
                time,
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                if let Some(button) = state.clicks.press(button, time, state.at) {
                    // Without a shell to hear it, the next read ends the thread.
                    let _ = say(&state.socket, &format!("click {button}"));
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: wl_region::WlRegion);
delegate_noop!(State: wl_subcompositor::WlSubcompositor);
delegate_noop!(State: wl_subsurface::WlSubsurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_surface::WlSurface);

pub fn run(mut socket: UnixStream) -> Result<(), Error> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut events): (GlobalList, EventQueue<State>) = registry_queue_init(&connection)?;
    let queue = events.handle();
    let mut state = State {
        // From 4 on, changes are told in pixels of the picture.
        makers: Makers {
            compositor: globals.bind(&queue, 4..=4, ())?,
            subcompositor: globals.bind(&queue, 1..=1, ())?,
            viewporter: globals.bind(&queue, 1..=1, ())?,
        },
        shm: globals.bind(&queue, 1..=1, ())?,
        layer_shell: globals.bind(&queue, 1..=4, ())?,
        fractional: globals.bind(&queue, 1..=1, ()).ok(),
        cursors: globals.bind(&queue, 1..=1, ()).ok(),
        pointer: None,
        at: (0.0, 0.0),
        clicks: Clicks::default(),
        screens: HashMap::new(),
        wanted: None,
        good: None,
        is_blank: false,
        is_hidden: true,
        border: Border::default(),
        reveal: None,
        revealed: None,
        prepared: None,
        answered: None,
        is_settling: false,
        socket: socket.try_clone()?,
        error: None,
    };
    let _seat: Option<wl_seat::WlSeat> = globals.bind(&queue, 1..=5, ()).ok();
    for global in globals.contents().clone_list() {
        if global.interface == wl_output::WlOutput::interface().name {
            state.add_screen(globals.registry(), global.name, global.version, &queue);
        }
    }

    let mut input = Input::default();
    loop {
        events.dispatch_pending(&mut state)?;
        if let Some(error) = state.error.take() {
            return Err(error);
        }
        events.flush()?;
        let Some(guard) = events.prepare_read() else {
            continue;
        };
        let (has_events, has_input) = {
            let fd = guard.connection_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN), PollFd::new(&socket, PollFlags::IN)];
            let wait = state.reveal.as_ref().map(|reveal| {
                let left = reveal.deadline().saturating_duration_since(Instant::now());
                Timespec { tv_sec: left.as_secs() as i64, tv_nsec: left.subsec_nanos().into() }
            });
            match poll(&mut fds, wait.as_ref()) {
                Err(rustix::io::Errno::INTR) => continue,
                result => result?,
            };
            (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
        };
        if has_events {
            match guard.read() {
                // Hyprland releases a buffer twice. The second time it is gone
                // already, which counts as nothing to read.
                Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
                result => {
                    result?;
                }
            }
        } else {
            drop(guard);
        }
        if has_input {
            let mut chunk = [0; 4096];
            let length = socket.read(&mut chunk)?;
            if length == 0 {
                return Ok(());
            }
            for line in input.add(&chunk[..length]) {
                match line {
                    Line::Draw(request) => state.want(request, &queue),
                    Line::Prepare(path) => {
                        if state.prepared.as_ref().is_none_or(|(prepared, _)| *prepared != path) {
                            state.prepared = Some((path, HashMap::new()));
                        }
                    }
                    Line::Forget => state.prepared = None,
                    Line::Hide => state.hide(&queue),
                    Line::Frame(border) => state.border = border,
                }
                state.settle(&connection, &queue);
            }
        }
        if state.reveal.as_ref().is_some_and(|reveal| Instant::now() >= reveal.deadline()) {
            state.end_reveal(&queue);
            state.draw(&connection, &queue)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_rounded_up_to_whole_pixels() {
        assert_eq!(in_pixels((1728, 1117), 2 * WHOLE), (3456, 2234));
        assert_eq!(in_pixels((1536, 864), WHOLE * 5 / 4), (1920, 1080));
        assert_eq!(in_pixels((1463, 914), 210), (2561, 1600));
    }
}
