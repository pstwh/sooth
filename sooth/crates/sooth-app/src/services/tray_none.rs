use super::Events;

pub struct TrayHandle;

impl TrayHandle {
    pub fn spawn(_events: Events) -> Option<Self> {
        None
    }

    pub fn set_recording(&self, _recording: bool) {}

    pub fn alive(&self) -> bool {
        false
    }
}
