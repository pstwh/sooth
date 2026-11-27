use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Window};
use x11rb::rust_connection::RustConnection;

use crate::frame::{Frame, PixelOrder};
use crate::source::{Opened, Source};

const LAYOUT_REFRESH: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Area {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

struct SharedMemory {
    segment: shm::Seg,
    pointer: *mut u8,
    length: usize,
}

unsafe impl Send for SharedMemory {}

impl SharedMemory {
    fn create(connection: &RustConnection, length: usize) -> Option<Self> {
        let segment = connection.generate_id().ok()?;
        let reply = connection
            .shm_create_segment(segment, length as u32, false)
            .ok()?
            .reply()
            .ok()?;
        let pointer = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                reply.shm_fd.as_raw_fd(),
                0,
            )
        };
        if pointer == libc::MAP_FAILED {
            let _ = connection.shm_detach(segment);
            return None;
        }
        Some(Self {
            segment,
            pointer: pointer.cast(),
            length,
        })
    }

    fn release(self, connection: &RustConnection) {
        unsafe {
            libc::munmap(self.pointer.cast(), self.length);
        }
        let _ = connection.shm_detach(self.segment);
        let _ = connection.flush();
    }
}

pub struct X11Source {
    connection: RustConnection,
    root: Window,
    order: PixelOrder,
    areas: Vec<Area>,
    shared: Option<SharedMemory>,
    shm_usable: bool,
    layout_checked: Instant,
}

fn pixel_order(connection: &RustConnection, screen_index: usize) -> Result<PixelOrder, String> {
    let setup = connection.setup();
    if setup.image_byte_order != ImageOrder::LSB_FIRST {
        return Err("servidor X com ordem de bytes não suportada".into());
    }
    let screen = &setup.roots[screen_index];
    let depth = screen.root_depth;
    let bits = setup
        .pixmap_formats
        .iter()
        .find(|format| format.depth == depth)
        .map(|format| format.bits_per_pixel)
        .unwrap_or(0);
    if bits != 32 {
        return Err(format!("profundidade de cor não suportada ({depth} bits, {bits} bpp)"));
    }
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|allowed| allowed.visuals.iter())
        .find(|visual| visual.visual_id == screen.root_visual)
        .ok_or("visual raiz não encontrado")?;
    match (visual.red_mask, visual.blue_mask) {
        (0x00ff_0000, 0x0000_00ff) => Ok(PixelOrder::Bgrx),
        (0x0000_00ff, 0x00ff_0000) => Ok(PixelOrder::Rgbx),
        _ => Err("formato de pixel do servidor X não suportado".into()),
    }
}

fn monitor_areas(connection: &RustConnection, root: Window, fallback: Area) -> Vec<Area> {
    let monitors = connection
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.monitors)
        .unwrap_or_default();
    let areas: Vec<Area> = monitors
        .iter()
        .filter(|monitor| monitor.width > 0 && monitor.height > 0)
        .map(|monitor| Area {
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
        })
        .collect();
    if areas.is_empty() { vec![fallback] } else { areas }
}

fn shm_supported(connection: &RustConnection) -> bool {
    connection
        .shm_query_version()
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|version| (version.major_version, version.minor_version) >= (1, 2))
}

pub fn open() -> Result<Opened, String> {
    let (connection, screen_index) =
        x11rb::connect(None).map_err(|err| format!("não foi possível conectar ao servidor X: {err}"))?;
    let order = pixel_order(&connection, screen_index)?;
    let screen = &connection.setup().roots[screen_index];
    let root = screen.root;
    let whole = Area {
        x: 0,
        y: 0,
        width: screen.width_in_pixels,
        height: screen.height_in_pixels,
    };
    let areas = monitor_areas(&connection, root, whole);
    let shm_usable = shm_supported(&connection);
    Ok(Opened {
        source: Box::new(X11Source {
            connection,
            root,
            order,
            areas,
            shared: None,
            shm_usable,
            layout_checked: Instant::now(),
        }),
        restore_token: None,
    })
}

impl X11Source {
    fn refresh_layout(&mut self) {
        if self.layout_checked.elapsed() < LAYOUT_REFRESH {
            return;
        }
        self.layout_checked = Instant::now();
        let screen = self
            .connection
            .get_geometry(self.root)
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        if let Some(geometry) = screen {
            let whole = Area {
                x: 0,
                y: 0,
                width: geometry.width,
                height: geometry.height,
            };
            self.areas = monitor_areas(&self.connection, self.root, whole);
        }
    }

    fn ensure_shared(&mut self, length: usize) -> bool {
        if !self.shm_usable {
            return false;
        }
        if self.shared.as_ref().is_some_and(|shared| shared.length >= length) {
            return true;
        }
        if let Some(old) = self.shared.take() {
            old.release(&self.connection);
        }
        self.shared = SharedMemory::create(&self.connection, length);
        if self.shared.is_none() {
            self.shm_usable = false;
        }
        self.shared.is_some()
    }

    fn frame(&self, area: Area, data: &[u8]) -> Option<Frame> {
        Frame::fitted_from(
            area.width as u32,
            area.height as u32,
            area.width as usize * 4,
            self.order,
            data,
        )
    }

    fn grab_shared(&mut self, area: Area) -> Option<Frame> {
        let length = area.width as usize * area.height as usize * 4;
        if !self.ensure_shared(length) {
            return None;
        }
        let shared = self.shared.as_ref()?;
        let reply = self
            .connection
            .shm_get_image(
                self.root,
                area.x,
                area.y,
                area.width,
                area.height,
                !0,
                ImageFormat::Z_PIXMAP.into(),
                shared.segment,
                0,
            )
            .ok()?
            .reply()
            .ok()?;
        if (reply.size as usize) < length {
            return None;
        }
        let data = unsafe { std::slice::from_raw_parts(shared.pointer, length) };
        self.frame(area, data)
    }

    fn grab_plain(&self, area: Area) -> Result<Option<Frame>, String> {
        let reply = self
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                area.x,
                area.y,
                area.width,
                area.height,
                !0,
            )
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        Ok(self.frame(area, &reply.data))
    }
}

impl Source for X11Source {
    fn backend(&self) -> &'static str {
        if self.shm_usable { "x11-shm" } else { "x11" }
    }

    fn grab(&mut self) -> Result<Vec<Option<Frame>>, String> {
        self.refresh_layout();
        let areas = self.areas.clone();
        let mut frames = Vec::with_capacity(areas.len());
        for area in areas {
            let frame = match self.grab_shared(area) {
                Some(frame) => Some(frame),
                None => self.grab_plain(area)?,
            };
            frames.push(frame);
        }
        Ok(frames)
    }
}

impl Drop for X11Source {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.take() {
            shared.release(&self.connection);
        }
    }
}
