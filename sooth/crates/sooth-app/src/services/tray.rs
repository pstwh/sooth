use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, Tray};

use super::{AppEvent, Events};
use crate::i18n::t;

pub struct AppTray {
    events: Events,
    recording: bool,
    idle: Vec<Icon>,
    busy: Vec<Icon>,
}

fn pixmap(png: &[u8]) -> Vec<Icon> {
    let Ok(image) = image::load_from_memory(png) else {
        return Vec::new();
    };
    let rgba = image.to_rgba8();
    let mut data = Vec::with_capacity(rgba.as_raw().len());
    for pixel in rgba.pixels() {
        let [r, g, b, a] = pixel.0;
        data.extend_from_slice(&[a, r, g, b]);
    }
    vec![Icon {
        width: rgba.width() as i32,
        height: rgba.height() as i32,
        data,
    }]
}

impl Tray for AppTray {
    fn id(&self) -> String {
        "sooth".into()
    }

    fn title(&self) -> String {
        if self.recording {
            t("tray.recording_title").into()
        } else {
            "sooth".into()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        if self.recording {
            self.busy.clone()
        } else {
            self.idle.clone()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.events.send(AppEvent::ShowWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: t("tray.show").into(),
                activate: Box::new(|tray: &mut Self| tray.events.send(AppEvent::ShowWindow)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.recording {
                    t("tray.stop_recording").into()
                } else {
                    t("tray.start_recording").into()
                },
                activate: Box::new(|tray: &mut Self| tray.events.send(AppEvent::ToggleRecording)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("tray.quit").into(),
                activate: Box::new(|tray: &mut Self| tray.events.send(AppEvent::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub struct TrayHandle {
    handle: ksni::blocking::Handle<AppTray>,
}

impl TrayHandle {
    pub fn spawn(events: Events) -> Option<Self> {
        let tray = AppTray {
            events,
            recording: false,
            idle: pixmap(include_bytes!("../../assets/tray.png")),
            busy: pixmap(include_bytes!("../../assets/tray-recording.png")),
        };
        tray.spawn().ok().map(|handle| Self { handle })
    }

    pub fn set_recording(&self, recording: bool) {
        self.handle.update(|tray| tray.recording = recording);
    }

    pub fn alive(&self) -> bool {
        !self.handle.is_closed()
    }
}
