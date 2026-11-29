use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

use libloading::Library;
use libloading::os::unix::{Library as UnixLibrary, RTLD_LOCAL, RTLD_NOW};

use crate::frame::{Frame, PixelOrder};

pub const LIBRARY_NAME: &str = "libsoothpw.so";
const ABI_VERSION: u32 = 1;
const ORDER_BGRX: u32 = 0;
const ORDER_RGBX: u32 = 1;
const TAKE_EMPTY: c_int = 0;
const TAKE_FRAME: c_int = 1;
const TAKE_ERROR: c_int = 2;
const TAKE_ENDED: c_int = 3;

#[repr(C)]
struct SoothPwFrame {
    width: u32,
    height: u32,
    stride: u32,
    order: u32,
    data: *mut u8,
    len: usize,
}

impl SoothPwFrame {
    fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            stride: 0,
            order: 0,
            data: null_mut(),
            len: 0,
        }
    }
}

type AbiVersionFn = unsafe extern "C" fn() -> u32;
type StartFn = unsafe extern "C" fn(c_int, *const u32, usize, *mut *mut c_char) -> *mut c_void;
type TakeFn = unsafe extern "C" fn(*const c_void, usize, *mut SoothPwFrame, *mut *mut c_char) -> c_int;
type FreeFrameFn = unsafe extern "C" fn(*mut SoothPwFrame);
type FreeStringFn = unsafe extern "C" fn(*mut c_char);
type StopFn = unsafe extern "C" fn(*mut c_void);

pub struct Pipewire {
    start: StartFn,
    take: TakeFn,
    free_frame: FreeFrameFn,
    free_string: FreeStringFn,
    stop: StopFn,
    _library: Library,
}

static PIPEWIRE: OnceLock<Result<Pipewire, String>> = OnceLock::new();

pub fn load() -> Result<&'static Pipewire, &'static str> {
    PIPEWIRE.get_or_init(open_first).as_ref().map_err(String::as_str)
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
}

pub fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        paths.push(dir.join(LIBRARY_NAME));
        paths.push(dir.join("..").join("lib").join("sooth").join(LIBRARY_NAME));
    }
    if let Some(data) = data_home() {
        paths.push(data.join("sooth").join("lib").join(LIBRARY_NAME));
    }
    paths
}

fn explain(path: &Path, detail: &str) -> String {
    if detail.contains("libpipewire") || detail.contains("libspa") {
        "Captura de tela no Wayland precisa da libpipewire-0.3 (instale o PipeWire)".into()
    } else {
        format!("não foi possível carregar {}: {detail}", path.display())
    }
}

fn open_first() -> Result<Pipewire, String> {
    let mut first_error = None;
    for path in candidates().into_iter().filter(|path| path.is_file()) {
        match open(&path) {
            Ok(pipewire) => return Ok(pipewire),
            Err(err) => {
                first_error.get_or_insert(err);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| {
        format!("Captura de tela no Wayland precisa da {LIBRARY_NAME}, que não foi encontrada junto do sooth")
    }))
}

fn open(path: &Path) -> Result<Pipewire, String> {
    let library: Library = unsafe { UnixLibrary::open(Some(path), RTLD_NOW | RTLD_LOCAL) }
        .map_err(|err| explain(path, &err.to_string()))?
        .into();
    let missing = |err: libloading::Error| format!("{} incompatível: {err}", path.display());
    unsafe {
        let version = *library.get::<AbiVersionFn>(b"soothpw_abi_version\0").map_err(missing)?;
        if version() != ABI_VERSION {
            return Err(format!("{} incompatível com esta versão do sooth", path.display()));
        }
        Ok(Pipewire {
            start: *library.get::<StartFn>(b"soothpw_start\0").map_err(missing)?,
            take: *library.get::<TakeFn>(b"soothpw_take\0").map_err(missing)?,
            free_frame: *library.get::<FreeFrameFn>(b"soothpw_free_frame\0").map_err(missing)?,
            free_string: *library.get::<FreeStringFn>(b"soothpw_free_string\0").map_err(missing)?,
            stop: *library.get::<StopFn>(b"soothpw_stop\0").map_err(missing)?,
            _library: library,
        })
    }
}

impl Pipewire {
    fn message(&self, text: *mut c_char) -> String {
        if text.is_null() {
            return "erro desconhecido".into();
        }
        let message = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
        unsafe { (self.free_string)(text) };
        message
    }

    pub fn start(&'static self, fd: OwnedFd, nodes: &[u32]) -> Result<Stream, String> {
        let mut error = null_mut();
        let handle = unsafe { (self.start)(fd.into_raw_fd(), nodes.as_ptr(), nodes.len(), &mut error) };
        if handle.is_null() {
            return Err(self.message(error));
        }
        Ok(Stream {
            pipewire: self,
            handle,
            screens: nodes.len(),
        })
    }
}

pub struct Stream {
    pipewire: &'static Pipewire,
    handle: *mut c_void,
    screens: usize,
}

unsafe impl Send for Stream {}

fn pixel_order(order: u32) -> Option<PixelOrder> {
    match order {
        ORDER_BGRX => Some(PixelOrder::Bgrx),
        ORDER_RGBX => Some(PixelOrder::Rgbx),
        _ => None,
    }
}

impl Stream {
    fn take(&self, index: usize) -> Result<Option<Frame>, String> {
        let mut raw = SoothPwFrame::empty();
        let mut error = null_mut();
        match unsafe { (self.pipewire.take)(self.handle, index, &mut raw, &mut error) } {
            TAKE_EMPTY => Ok(None),
            TAKE_FRAME => {
                let frame = (!raw.data.is_null())
                    .then(|| unsafe { std::slice::from_raw_parts(raw.data, raw.len) })
                    .zip(pixel_order(raw.order))
                    .and_then(|(data, order)| {
                        Frame::fitted_from(raw.width, raw.height, raw.stride as usize, order, data)
                    });
                unsafe { (self.pipewire.free_frame)(&mut raw) };
                Ok(frame)
            }
            TAKE_ERROR => Err(format!("PipeWire: {}", self.pipewire.message(error))),
            TAKE_ENDED => Err("a captura de tela foi encerrada pelo sistema".into()),
            _ => Err(format!("resposta inválida da {LIBRARY_NAME}")),
        }
    }

    pub fn grab(&mut self) -> Result<Vec<Option<Frame>>, String> {
        (0..self.screens).map(|index| self.take(index)).collect()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { (self.pipewire.stop)(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn missing_pipewire_is_explained() {
        let path = Path::new("/opt/sooth/lib/sooth/libsoothpw.so");
        let message = explain(
            path,
            "libpipewire-0.3.so.0: cannot open shared object file: No such file or directory",
        );
        assert_eq!(
            message,
            "Captura de tela no Wayland precisa da libpipewire-0.3 (instale o PipeWire)"
        );
        let other = explain(path, "invalid ELF header");
        assert!(other.contains("/opt/sooth/lib/sooth/libsoothpw.so"));
        assert!(other.contains("invalid ELF header"));
    }

    #[test]
    fn library_is_searched_next_to_the_executable_first() {
        let paths = candidates();
        let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(paths[0], exe_dir.join(LIBRARY_NAME));
        assert_eq!(
            paths[1],
            exe_dir.join("..").join("lib").join("sooth").join(LIBRARY_NAME)
        );
        assert!(paths.iter().all(|path| path.ends_with(LIBRARY_NAME)));
    }

    #[test]
    fn library_reports_errors_across_the_boundary() {
        let Some(path) = std::env::var_os("SOOTH_PW_LIB").map(PathBuf::from) else {
            return;
        };
        let pipewire: &'static Pipewire = Box::leak(Box::new(open(&path).unwrap()));
        let null = std::fs::File::open("/dev/null").unwrap();
        let err = pipewire.start(OwnedFd::from(null), &[]).err().unwrap();
        assert_eq!(err, "nenhuma tela selecionada");
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        match pipewire.start(OwnedFd::from(ours), &[42]) {
            Err(err) => assert!(err.starts_with("PipeWire"), "{err}"),
            Ok(mut stream) => {
                std::thread::sleep(Duration::from_millis(300));
                if let Ok(frames) = stream.grab() {
                    assert_eq!(frames.len(), 1);
                    assert!(frames[0].is_none());
                }
                let stopping = Instant::now();
                drop(stream);
                assert!(stopping.elapsed() < Duration::from_secs(2));
            }
        }
    }

    #[test]
    fn library_streams_frames_from_a_node() {
        let (Some(path), Some(node), Some(runtime)) = (
            std::env::var_os("SOOTH_PW_LIB").map(PathBuf::from),
            std::env::var("SOOTH_PW_NODE")
                .ok()
                .and_then(|node| node.parse::<u32>().ok()),
            std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        ) else {
            return;
        };
        let pipewire: &'static Pipewire = Box::leak(Box::new(open(&path).unwrap()));
        let socket = UnixStream::connect(runtime.join("pipewire-0")).unwrap();
        let mut stream = pipewire.start(OwnedFd::from(socket), &[node]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let frame = loop {
            let mut frames = stream.grab().unwrap();
            if let Some(frame) = frames.pop().flatten() {
                break frame;
            }
            assert!(Instant::now() < deadline, "no frame arrived");
            std::thread::sleep(Duration::from_millis(100));
        };
        println!(
            "{}x{} {:?} {:?}",
            frame.width,
            frame.height,
            frame.order,
            &frame.data[..4]
        );
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.data.len(), frame.stride * frame.height as usize);
    }
}
