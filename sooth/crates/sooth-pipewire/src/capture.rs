use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

pub const ORDER_BGRX: u32 = 0;
pub const ORDER_RGBX: u32 = 1;

const COPY_INTERVAL: Duration = Duration::from_millis(900);
const READY_TIMEOUT: Duration = Duration::from_secs(10);

pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub order: u32,
    pub data: Vec<u8>,
}

#[derive(Default)]
struct Slot {
    frame: Option<RawFrame>,
    error: Option<String>,
}

type Slots = Arc<Vec<Mutex<Slot>>>;

pub enum Taken {
    Empty,
    Frame(RawFrame),
    Error(String),
    Ended,
    Missing,
}

pub struct Capture {
    slots: Slots,
    quit: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

impl Capture {
    pub fn start(fd: OwnedFd, nodes: Vec<u32>) -> Result<Self, String> {
        if nodes.is_empty() {
            return Err("nenhuma tela selecionada".into());
        }
        let slots: Slots = Arc::new(nodes.iter().map(|_| Mutex::new(Slot::default())).collect());
        let (quit, quit_receiver) = pw::channel::channel::<()>();
        let (ready, ready_receiver) = std::sync::mpsc::channel::<Result<(), String>>();
        let thread_slots = slots.clone();
        let thread = std::thread::Builder::new()
            .name("screen-pipewire".into())
            .spawn(move || {
                if let Err(err) = run(fd, &nodes, thread_slots, quit_receiver, &ready) {
                    let _ = ready.send(Err(err));
                }
            })
            .map_err(|err| err.to_string())?;
        let capture = Self {
            slots,
            quit: Some(quit),
            thread: Some(thread),
        };
        match ready_receiver.recv_timeout(READY_TIMEOUT) {
            Ok(Ok(())) => Ok(capture),
            Ok(Err(err)) => Err(format!("PipeWire: {err}")),
            Err(_) => Err("PipeWire não respondeu".into()),
        }
    }

    pub fn take(&self, index: usize) -> Taken {
        if self.thread.as_ref().is_none_or(|thread| thread.is_finished()) {
            return Taken::Ended;
        }
        let Some(slot) = self.slots.get(index) else {
            return Taken::Missing;
        };
        let mut slot = lock(slot);
        if let Some(error) = slot.error.take() {
            return Taken::Error(error);
        }
        match slot.frame.take() {
            Some(frame) => Taken::Frame(frame),
            None => Taken::Empty,
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(quit) = self.quit.take() {
            let _ = quit.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn format_params() -> Result<Vec<u8>, String> {
    let object = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1920,
                height: 1080
            },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle {
                width: 8192,
                height: 8192
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 1, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 2, denom: 1 }
        ),
    );
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &spa::pod::Value::Object(object))
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|err| format!("{err:?}"))
}

struct StreamState {
    info: VideoInfoRaw,
    order: Option<u32>,
    copied: Option<Instant>,
}

fn copy_frame(buffer: &mut pw::buffer::Buffer, state: &StreamState) -> Option<RawFrame> {
    let order = state.order?;
    let size = state.info.size();
    let (width, height) = (size.width as usize, size.height as usize);
    if width == 0 || height == 0 {
        return None;
    }
    let datas = buffer.datas_mut();
    let data = datas.first_mut()?;
    let chunk = data.chunk();
    let (offset, used, stride) = (chunk.offset() as usize, chunk.size() as usize, chunk.stride());
    if used == 0 {
        return None;
    }
    let stride = if stride > 0 { stride as usize } else { width * 4 };
    let bytes = data.data()?;
    let length = stride * (height - 1) + width * 4;
    if stride < width * 4 || bytes.len() < offset + length {
        return None;
    }
    Some(RawFrame {
        width: width as u32,
        height: height as u32,
        stride: stride as u32,
        order,
        data: bytes[offset..offset + length].to_vec(),
    })
}

fn run(
    fd: OwnedFd,
    nodes: &[u32],
    slots: Slots,
    quit: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|err| err.to_string())?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|err| err.to_string())?;
    let core = context.connect_fd_rc(fd, None).map_err(|err| err.to_string())?;
    let quit_loop = mainloop.clone();
    let _quit = quit.attach(mainloop.loop_(), move |_| quit_loop.quit());
    let params = format_params()?;
    let mut streams = Vec::new();
    let mut listeners = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let stream = pw::stream::StreamRc::new(
            core.clone(),
            "sooth-screen",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|err| err.to_string())?;
        let param_slots = slots.clone();
        let process_slots = slots.clone();
        let state_slots = slots.clone();
        let listener = stream
            .add_local_listener_with_user_data(StreamState {
                info: VideoInfoRaw::default(),
                order: None,
                copied: None,
            })
            .state_changed(move |_, _, _, new| {
                if let pw::stream::StreamState::Error(message) = new {
                    lock(&state_slots[index]).error = Some(message);
                }
            })
            .param_changed(move |_, state, id, param| {
                let Some(param) = param else { return };
                if id != spa::param::ParamType::Format.as_raw() || state.info.parse(param).is_err() {
                    return;
                }
                state.order = match state.info.format() {
                    VideoFormat::BGRx | VideoFormat::BGRA => Some(ORDER_BGRX),
                    VideoFormat::RGBx | VideoFormat::RGBA => Some(ORDER_RGBX),
                    _ => None,
                };
                if state.order.is_none() {
                    lock(&param_slots[index]).error = Some("formato de vídeo não suportado".into());
                }
            })
            .process(move |stream, state| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                if state.copied.is_some_and(|at| at.elapsed() < COPY_INTERVAL) {
                    return;
                }
                if let Some(frame) = copy_frame(&mut buffer, state) {
                    state.copied = Some(Instant::now());
                    lock(&process_slots[index]).frame = Some(frame);
                }
            })
            .register()
            .map_err(|err| err.to_string())?;
        let mut pods = [Pod::from_bytes(&params).ok_or("parâmetros de vídeo inválidos")?];
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(*node),
                pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut pods,
            )
            .map_err(|err| err.to_string())?;
        streams.push(stream);
        listeners.push(listener);
    }
    let _ = ready.send(Ok(()));
    mainloop.run();
    for stream in &streams {
        let _ = stream.disconnect();
    }
    Ok(())
}
