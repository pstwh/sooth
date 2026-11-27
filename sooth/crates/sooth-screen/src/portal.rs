use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType, StartCastOptions};
use ashpd::desktop::{CreateSessionOptions, Session};
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

use crate::frame::{Frame, PixelOrder};
use crate::source::{Opened, Source};

const COPY_INTERVAL: Duration = Duration::from_millis(900);
const CANCEL_POLL: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Slot {
    frame: Option<Frame>,
    error: Option<String>,
}

type Slots = Arc<Vec<Mutex<Slot>>>;

pub struct PortalSource {
    slots: Slots,
    quit: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    session: Option<Session<Screencast>>,
}

fn lock(slot: &Mutex<Slot>) -> std::sync::MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

fn describe(err: ashpd::Error) -> String {
    match err {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
            "captura de tela não autorizada no diálogo do sistema".into()
        }
        other => format!("portal de captura de tela: {other}"),
    }
}

async fn until(stopped: &dyn Fn() -> bool) {
    while !stopped() {
        async_io::Timer::after(CANCEL_POLL).await;
    }
}

pub fn open(restore_token: Option<&str>, stopped: &dyn Fn() -> bool) -> Result<Opened, String> {
    let (session, nodes, token, fd) = futures_lite::future::block_on(async {
        let proxy = Screencast::new().await.map_err(describe)?;
        let session = proxy
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(describe)?;
        proxy
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::HIDDEN)
                    .set_sources(SourceType::MONITOR)
                    .set_multiple(true)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(restore_token),
            )
            .await
            .map_err(describe)?
            .response()
            .map_err(describe)?;
        let start = async { Some(proxy.start(&session, None, StartCastOptions::default()).await) };
        let cancel = async {
            until(stopped).await;
            None
        };
        let Some(started) = futures_lite::future::or(start, cancel).await else {
            let _ = session.close().await;
            return Err("captura de tela cancelada antes da autorização".to_string());
        };
        let streams = started.map_err(describe)?.response().map_err(describe)?;
        let nodes: Vec<u32> = streams
            .streams()
            .iter()
            .map(|stream| stream.pipe_wire_node_id())
            .collect();
        let token = streams.restore_token().map(str::to_string);
        let fd = proxy
            .open_pipe_wire_remote(&session, Default::default())
            .await
            .map_err(describe)?;
        Ok::<_, String>((session, nodes, token, fd))
    })?;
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
    let source = PortalSource {
        slots,
        quit: Some(quit),
        thread: Some(thread),
        session: Some(session),
    };
    match ready_receiver.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(Opened {
            source: Box::new(source),
            restore_token: token,
        }),
        Ok(Err(err)) => Err(format!("PipeWire: {err}")),
        Err(_) => Err("PipeWire não respondeu".into()),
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
    order: Option<PixelOrder>,
    copied: Option<Instant>,
}

fn copy_frame(buffer: &mut pw::buffer::Buffer, state: &StreamState) -> Option<Frame> {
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
    let needed = offset + stride * (height - 1) + width * 4;
    if stride < width * 4 || bytes.len() < needed {
        return None;
    }
    Frame::fitted_from(width as u32, height as u32, stride, order, &bytes[offset..])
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
                    VideoFormat::BGRx | VideoFormat::BGRA => Some(PixelOrder::Bgrx),
                    VideoFormat::RGBx | VideoFormat::RGBA => Some(PixelOrder::Rgbx),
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

impl Source for PortalSource {
    fn backend(&self) -> &'static str {
        "portal-pipewire"
    }

    fn skips_unchanged(&self) -> bool {
        true
    }

    fn grab(&mut self) -> Result<Vec<Option<Frame>>, String> {
        if self.thread.as_ref().is_some_and(|thread| thread.is_finished()) {
            return Err("a captura de tela foi encerrada pelo sistema".into());
        }
        let mut frames = Vec::with_capacity(self.slots.len());
        for slot in self.slots.iter() {
            let mut slot = lock(slot);
            if let Some(error) = slot.error.take() {
                return Err(format!("PipeWire: {error}"));
            }
            frames.push(slot.frame.take());
        }
        Ok(frames)
    }
}

impl Drop for PortalSource {
    fn drop(&mut self) {
        if let Some(quit) = self.quit.take() {
            let _ = quit.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(session) = self.session.take() {
            let _ = futures_lite::future::block_on(session.close());
        }
    }
}
