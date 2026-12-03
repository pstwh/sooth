use std::ffi::{CString, c_char, c_int, c_void};
use std::os::fd::{FromRawFd, OwnedFd};
use std::ptr::null_mut;

use crate::capture::{Capture, Taken};

pub const ABI_VERSION: u32 = 1;

pub const TAKE_EMPTY: c_int = 0;
pub const TAKE_FRAME: c_int = 1;
pub const TAKE_ERROR: c_int = 2;
pub const TAKE_ENDED: c_int = 3;
pub const TAKE_INVALID: c_int = -1;

#[repr(C)]
pub struct SoothPwFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub order: u32,
    pub data: *mut u8,
    pub len: usize,
}

unsafe fn write_error(error: *mut *mut c_char, message: String) {
    if error.is_null() {
        return;
    }
    let message = CString::new(message.replace('\0', "")).unwrap_or_default();
    unsafe { *error = message.into_raw() };
}

#[unsafe(no_mangle)]
pub extern "C" fn soothpw_abi_version() -> u32 {
    ABI_VERSION
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn soothpw_start(
    fd: c_int,
    nodes: *const u32,
    count: usize,
    error: *mut *mut c_char,
) -> *mut c_void {
    if fd < 0 {
        unsafe { write_error(error, "invalid PipeWire file descriptor".into()) };
        return null_mut();
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let nodes = if nodes.is_null() || count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(nodes, count) }.to_vec()
    };
    match Capture::start(fd, nodes) {
        Ok(capture) => Box::into_raw(Box::new(capture)).cast::<c_void>(),
        Err(message) => {
            unsafe { write_error(error, message) };
            null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn soothpw_take(
    capture: *const c_void,
    index: usize,
    frame: *mut SoothPwFrame,
    error: *mut *mut c_char,
) -> c_int {
    let Some(capture) = (unsafe { capture.cast::<Capture>().as_ref() }) else {
        return TAKE_INVALID;
    };
    match capture.take(index) {
        Taken::Empty => TAKE_EMPTY,
        Taken::Ended => TAKE_ENDED,
        Taken::Missing => TAKE_INVALID,
        Taken::Error(message) => {
            unsafe { write_error(error, message) };
            TAKE_ERROR
        }
        Taken::Frame(raw) => {
            if frame.is_null() {
                return TAKE_INVALID;
            }
            let data = Box::into_raw(raw.data.into_boxed_slice());
            unsafe {
                *frame = SoothPwFrame {
                    width: raw.width,
                    height: raw.height,
                    stride: raw.stride,
                    order: raw.order,
                    data: data.cast::<u8>(),
                    len: data.len(),
                };
            }
            TAKE_FRAME
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn soothpw_free_frame(frame: *mut SoothPwFrame) {
    let Some(frame) = (unsafe { frame.as_mut() }) else {
        return;
    };
    if !frame.data.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(frame.data, frame.len)) });
    }
    frame.data = null_mut();
    frame.len = 0;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn soothpw_free_string(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn soothpw_stop(capture: *mut c_void) {
    if !capture.is_null() {
        drop(unsafe { Box::from_raw(capture.cast::<Capture>()) });
    }
}
