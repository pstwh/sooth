use crate::frame::Frame;

pub trait Source: Send {
    fn backend(&self) -> &'static str;
    fn grab(&mut self) -> Result<Vec<Option<Frame>>, String>;
    fn skips_unchanged(&self) -> bool {
        false
    }
}

pub struct Opened {
    pub source: Box<dyn Source>,
    pub restore_token: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Portal,
    PortalUnavailable,
    X11,
    Gdi,
    Unsupported,
}

impl Platform {
    pub fn available(self) -> bool {
        matches!(self, Platform::Portal | Platform::X11 | Platform::Gdi)
    }
}

#[cfg(target_os = "linux")]
pub fn portal_problem() -> Option<&'static str> {
    crate::pwlib::load().err()
}

#[cfg(not(target_os = "linux"))]
pub fn portal_problem() -> Option<&'static str> {
    None
}

pub fn platform() -> Platform {
    if cfg!(windows) {
        return Platform::Gdi;
    }
    if !cfg!(target_os = "linux") {
        return Platform::Unsupported;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind.eq_ignore_ascii_case("wayland"));
    if wayland {
        if portal_problem().is_none() {
            Platform::Portal
        } else {
            Platform::PortalUnavailable
        }
    } else if std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
        Platform::X11
    } else {
        Platform::Unsupported
    }
}

#[cfg(target_os = "linux")]
pub fn open(restore_token: Option<&str>, stopped: &dyn Fn() -> bool) -> Result<Opened, String> {
    match platform() {
        Platform::Portal | Platform::PortalUnavailable => crate::portal::open(restore_token, stopped),
        Platform::X11 => crate::x11::open(),
        _ => Err(crate::i18n::t("screen.no_graphical_session").into()),
    }
}

#[cfg(windows)]
pub fn open(_restore_token: Option<&str>, _stopped: &dyn Fn() -> bool) -> Result<Opened, String> {
    crate::gdi::open()
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn open(_restore_token: Option<&str>, _stopped: &dyn Fn() -> bool) -> Result<Opened, String> {
    Err(crate::i18n::t("screen.unsupported_system").into())
}
