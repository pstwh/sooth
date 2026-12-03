use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, EnumDisplayMonitors, GetDC, HBITMAP, HDC, HGDIOBJ, HMONITOR, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::core::BOOL;

use crate::frame::{Frame, PixelOrder};
use crate::i18n::t;
use crate::source::{Opened, Source};

const LAYOUT_REFRESH: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

struct Surface {
    area: Area,
    context: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
}

impl Surface {
    fn create(screen: HDC, area: Area) -> Option<Self> {
        unsafe {
            let context = CreateCompatibleDC(Some(screen));
            if context.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: area.width,
                    biHeight: -area.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(context), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(context);
                return None;
            };
            let previous = SelectObject(context, bitmap.into());
            Some(Self {
                area,
                context,
                bitmap,
                previous,
                bits: bits.cast(),
            })
        }
    }

    fn capture(&self, screen: HDC) -> Option<Frame> {
        let Area { x, y, width, height } = self.area;
        unsafe {
            BitBlt(self.context, 0, 0, width, height, Some(screen), x, y, SRCCOPY).ok()?;
        }
        let length = width as usize * height as usize * 4;
        let data = unsafe { std::slice::from_raw_parts(self.bits, length) };
        Frame::fitted_from(width as u32, height as u32, width as usize * 4, PixelOrder::Bgrx, data)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.context, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.context);
        }
    }
}

unsafe extern "system" fn collect_monitor(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> BOOL {
    let areas = unsafe { &mut *(data.0 as *mut Vec<Area>) };
    let rect = unsafe { *rect };
    let area = Area {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    };
    if area.width > 0 && area.height > 0 {
        areas.push(area);
    }
    BOOL(1)
}

fn monitor_areas() -> Vec<Area> {
    let mut areas: Vec<Area> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut areas as *mut Vec<Area> as isize),
        );
    }
    areas
}

pub struct GdiSource {
    surfaces: Vec<Surface>,
    layout_checked: Instant,
}

unsafe impl Send for GdiSource {}

pub fn open() -> Result<Opened, String> {
    let mut source = GdiSource {
        surfaces: Vec::new(),
        layout_checked: Instant::now(),
    };
    source.rebuild()?;
    Ok(Opened {
        source: Box::new(source),
        restore_token: None,
    })
}

impl GdiSource {
    fn rebuild(&mut self) -> Result<(), String> {
        let areas = monitor_areas();
        if areas.is_empty() {
            return Err(t("screen.no_monitor").into());
        }
        if areas.len() == self.surfaces.len() && areas.iter().zip(&self.surfaces).all(|(a, s)| *a == s.area) {
            return Ok(());
        }
        let screen = unsafe { GetDC(None) };
        let surfaces: Vec<Surface> = areas
            .into_iter()
            .filter_map(|area| Surface::create(screen, area))
            .collect();
        unsafe {
            ReleaseDC(None, screen);
        }
        if surfaces.is_empty() {
            return Err(t("screen.gdi_prepare_failed").into());
        }
        self.surfaces = surfaces;
        Ok(())
    }
}

impl Source for GdiSource {
    fn backend(&self) -> &'static str {
        "gdi"
    }

    fn grab(&mut self) -> Result<Vec<Option<Frame>>, String> {
        if self.layout_checked.elapsed() >= LAYOUT_REFRESH {
            self.layout_checked = Instant::now();
            self.rebuild()?;
        }
        let screen = unsafe { GetDC(None) };
        let frames = self.surfaces.iter().map(|surface| surface.capture(screen)).collect();
        unsafe {
            ReleaseDC(None, screen);
        }
        Ok(frames)
    }
}
