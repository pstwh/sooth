#[cfg(target_os = "linux")]
#[path = "linux/capture.rs"]
mod capture;
#[cfg(not(target_os = "linux"))]
#[path = "portable/capture.rs"]
mod capture;
mod i18n;

#[cfg(target_os = "linux")]
#[path = "linux/devices.rs"]
pub mod devices;
#[cfg(not(target_os = "linux"))]
#[path = "portable/devices.rs"]
pub mod devices;

#[cfg(target_os = "linux")]
#[path = "linux/micdetect.rs"]
pub mod micdetect;
#[cfg(windows)]
#[path = "portable/micdetect_windows.rs"]
pub mod micdetect;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "portable/micdetect_none.rs"]
pub mod micdetect;

#[cfg(target_os = "linux")]
#[path = "linux/player.rs"]
mod player;
#[cfg(not(target_os = "linux"))]
#[path = "portable/player.rs"]
mod player;

mod mixer;
mod recorder;
#[cfg(not(target_os = "linux"))]
mod resample;

pub use micdetect::MicProbe;
pub use player::Player;
pub use recorder::{Levels, MixMode, Recorder, RecorderError, RecorderState, RecordingResult};
