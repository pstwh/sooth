use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use egui::{Align2, Color32, Sense, TextureHandle, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::i18n::{t, tf};
use crate::services::{AppEvent, Events};

pub enum Slot<T> {
    Loading,
    Ready(T),
    Failed,
}

const PEAK_WORKERS: usize = 2;
const IMAGE_WORKERS: usize = 4;
const IMAGE_RECHECK: std::time::Duration = std::time::Duration::from_secs(2);

type Job = (String, PathBuf);

struct Jobs {
    waiting: Vec<Job>,
    workers: usize,
    limit: usize,
    run: fn(Job, &Events),
}

impl Jobs {
    fn new(limit: usize, run: fn(Job, &Events)) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            waiting: Vec::new(),
            workers: 0,
            limit,
            run,
        }))
    }
}

fn submit(jobs: &Arc<Mutex<Jobs>>, job: Job, events: &Events) {
    let mut queue = jobs.lock().unwrap_or_else(|e| e.into_inner());
    queue.waiting.push(job);
    if queue.workers < queue.limit {
        queue.workers += 1;
        let jobs = jobs.clone();
        let events = events.clone();
        std::thread::spawn(move || work(jobs, events));
    }
}

fn work(jobs: Arc<Mutex<Jobs>>, events: Events) {
    loop {
        let (job, run) = {
            let mut queue = jobs.lock().unwrap_or_else(|e| e.into_inner());
            match queue.waiting.pop() {
                Some(job) => (job, queue.run),
                None => {
                    queue.workers -= 1;
                    return;
                }
            }
        };
        run(job, &events);
    }
}

fn compute_peaks((key, path): Job, events: &Events) {
    let result = oggopus::load_or_compute_peaks_at(&path, &peaks_cache(&path)).map_err(|e| e.to_string());
    events.send(AppEvent::Peaks { key, result });
}

fn load_image((key, path): Job, events: &Events) {
    let image = decode_image(&path);
    events.send(AppEvent::Image { key, image });
}

pub struct Media {
    events: Events,
    peak_jobs: Arc<Mutex<Jobs>>,
    image_jobs: Arc<Mutex<Jobs>>,
    images: HashMap<String, (Option<SystemTime>, Slot<TextureHandle>)>,
    image_checked: HashMap<String, std::time::Instant>,
    pending_images: HashMap<String, Option<SystemTime>>,
    peaks: HashMap<String, Slot<Arc<Vec<f32>>>>,
    pub player: Option<(String, sooth_audio::Player)>,
    pub error: Option<String>,
    sessions: HashMap<String, (std::time::Instant, Option<sooth_recordings::Session>)>,
}

fn decode_image(path: &Path) -> Option<egui::ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return None;
    }
    let decoded = image::load_from_memory(&bytes).ok()?;
    let decoded = if decoded.width() > 2400 || decoded.height() > 2400 {
        decoded.thumbnail(2400, 2400)
    } else {
        decoded
    };
    let rgba = decoded.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

pub fn peaks_cache(audio: &Path) -> PathBuf {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    audio.hash(&mut hasher);
    if let Ok(meta) = std::fs::metadata(audio) {
        meta.len().hash(&mut hasher);
        meta.modified().ok().hash(&mut hasher);
    }
    crate::settings::cache_dir()
        .join("peaks")
        .join(format!("{:016x}.json", hasher.finish()))
}

type OpusCache = HashMap<PathBuf, (std::time::Instant, Option<SystemTime>, bool)>;

static OPUS_CACHE: std::sync::LazyLock<std::sync::Mutex<OpusCache>> = std::sync::LazyLock::new(Default::default);

pub fn is_opus(path: &Path) -> bool {
    let mut cache = OPUS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((checked, _, value)) = cache.get(path)
        && checked.elapsed() < IMAGE_RECHECK
    {
        return *value;
    }
    let modified = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    if let Some((checked, stamp, value)) = cache.get_mut(path)
        && *stamp == modified
    {
        *checked = std::time::Instant::now();
        return *value;
    }
    let value = detect_opus(path);
    cache.insert(path.to_path_buf(), (std::time::Instant::now(), modified, value));
    value
}

fn detect_opus(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !matches!(ext.as_str(), "ogg" | "opus" | "oga") {
        return false;
    }
    std::fs::File::open(path)
        .ok()
        .and_then(|mut file| {
            use std::io::Read;
            let mut header = [0u8; 64];
            let read = file.read(&mut header).ok()?;
            Some(header[..read].windows(8).any(|w| w == b"OpusHead"))
        })
        .unwrap_or(false)
}

pub fn open_external(path: &Path) {
    #[cfg(target_os = "linux")]
    let _ = sooth_tools::process::command("xdg-open").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = sooth_tools::process::command("open").arg(path).spawn();
    #[cfg(windows)]
    let _ = sooth_tools::process::command("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
}

pub fn open_url(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = sooth_tools::process::command("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = sooth_tools::process::command("open").arg(url).spawn();
    #[cfg(windows)]
    let _ = sooth_tools::process::command("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    if total >= 3600 {
        format!("{}:{:02}:{:02}", total / 3600, (total % 3600) / 60, total % 60)
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

impl Media {
    pub fn new(events: Events) -> Self {
        Self {
            events,
            peak_jobs: Jobs::new(PEAK_WORKERS, compute_peaks),
            image_jobs: Jobs::new(IMAGE_WORKERS, load_image),
            images: HashMap::new(),
            image_checked: HashMap::new(),
            pending_images: HashMap::new(),
            peaks: HashMap::new(),
            player: None,
            error: None,
            sessions: HashMap::new(),
        }
    }

    pub fn session(&mut self, id: &str) -> Option<sooth_recordings::Session> {
        let fresh = self
            .sessions
            .get(id)
            .is_some_and(|(at, _)| at.elapsed() < std::time::Duration::from_secs(5));
        if !fresh {
            self.sessions
                .insert(id.to_string(), (std::time::Instant::now(), sooth_recordings::load(id)));
        }
        self.sessions.get(id).and_then(|(_, s)| s.clone())
    }

    pub fn forget_sessions(&mut self) {
        self.sessions.clear();
    }

    pub fn clear(&mut self) {
        self.images.clear();
        self.image_checked.clear();
        self.image_jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .clear();
        self.pending_images.clear();
        self.peaks.clear();
        self.peak_jobs.lock().unwrap_or_else(|e| e.into_inner()).waiting.clear();
        self.player = None;
    }

    pub fn image(&mut self, key: &str, path: &Path) -> Option<&TextureHandle> {
        let recently_checked = self.images.contains_key(key)
            && self
                .image_checked
                .get(key)
                .is_some_and(|at| at.elapsed() < IMAGE_RECHECK);
        if !recently_checked && !self.pending_images.contains_key(key) {
            self.image_checked.insert(key.to_string(), std::time::Instant::now());
            let modified = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
            let stale = match self.images.get(key) {
                Some((stamp, _)) => *stamp != modified,
                None => true,
            };
            if stale {
                self.pending_images.insert(key.to_string(), modified);
                if !self.images.contains_key(key) {
                    self.images.insert(key.to_string(), (modified, Slot::Loading));
                }
                submit(&self.image_jobs, (key.to_string(), path.to_path_buf()), &self.events);
            }
        }
        match self.images.get(key) {
            Some((_, Slot::Ready(texture))) => Some(texture),
            _ => None,
        }
    }

    pub fn image_bytes(&mut self, ctx: &egui::Context, key: &str, data: &[u8]) -> Option<TextureHandle> {
        if let Some((_, Slot::Ready(texture))) = self.images.get(key) {
            return Some(texture.clone());
        }
        if matches!(self.images.get(key), Some((_, Slot::Failed))) {
            return None;
        }
        let decoded = image::load_from_memory(data).ok().map(|img| {
            let img = if img.width() > 2400 || img.height() > 2400 {
                img.thumbnail(2400, 2400)
            } else {
                img
            };
            let rgba = img.to_rgba8();
            egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
        });
        let slot = match decoded {
            Some(image) => Slot::Ready(ctx.load_texture(format!("bytes:{key}"), image, egui::TextureOptions::LINEAR)),
            None => Slot::Failed,
        };
        self.images.insert(key.to_string(), (None, slot));
        match self.images.get(key) {
            Some((_, Slot::Ready(texture))) => Some(texture.clone()),
            _ => None,
        }
    }

    pub fn image_failed(&self, key: &str) -> bool {
        matches!(self.images.get(key), Some((_, Slot::Failed)))
    }

    pub fn image_loaded(&mut self, ctx: &egui::Context, key: String, image: Option<egui::ColorImage>) {
        let stamp = self.pending_images.remove(&key).flatten();
        let slot = match image {
            Some(image) => Slot::Ready(ctx.load_texture(format!("img:{key}"), image, egui::TextureOptions::LINEAR)),
            None => Slot::Failed,
        };
        self.images.insert(key, (stamp, slot));
    }

    pub fn peaks_loaded(&mut self, key: String, result: Result<Vec<f32>, String>) {
        self.peaks.insert(
            key,
            match result {
                Ok(peaks) => Slot::Ready(Arc::new(peaks)),
                Err(_) => Slot::Failed,
            },
        );
    }

    fn request_peaks(&mut self, key: &str, path: &Path) {
        if self.peaks.contains_key(key) {
            return;
        }
        self.peaks.insert(key.to_string(), Slot::Loading);
        submit(&self.peak_jobs, (key.to_string(), path.to_path_buf()), &self.events);
    }

    pub fn toggle_play(&mut self, key: &str, path: &Path) {
        if let Some((current, player)) = &self.player
            && current == key
        {
            player.toggle();
            return;
        }
        match sooth_audio::Player::open(path) {
            Ok(player) => {
                player.play();
                self.player = Some((key.to_string(), player));
            }
            Err(err) => self.error = Some(tf("media.open_audio_failed", &[("error", &err)])),
        }
    }

    pub fn position_of(&self, key: &str) -> Option<f64> {
        match &self.player {
            Some((k, player)) if k == key => Some(player.position()),
            _ => None,
        }
    }

    pub fn seek_seconds(&mut self, key: &str, path: &Path, seconds: f64) {
        if !matches!(&self.player, Some((k, _)) if k == key) {
            self.toggle_play(key, path);
        }
        if let Some((k, player)) = &self.player
            && k == key
        {
            player.seek(seconds.max(0.0));
        }
    }

    pub fn poll(&mut self) -> bool {
        if let Some((_, player)) = &self.player {
            if player.failed() {
                self.player = None;
                self.error = Some(t("media.playback_failed").into());
                return false;
            }
            return player.is_playing();
        }
        false
    }

    pub fn audio_widget(&mut self, ui: &mut Ui, key: &str, path: &Path, width: f32) -> egui::Response {
        let idle = sooth_api::file_name(path);
        self.audio_widget_labeled(ui, key, path, width, &idle)
    }

    pub fn audio_widget_labeled(
        &mut self,
        ui: &mut Ui,
        key: &str,
        path: &Path,
        width: f32,
        idle_label: &str,
    ) -> egui::Response {
        let palette = Palette::of(ui.ctx());
        let opus = is_opus(path);
        let frame = egui::Frame::new()
            .fill(palette.fill)
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(12, 8));
        frame
            .show(ui, |ui| {
                ui.set_width(width.min(ui.available_width()) - 24.0);
                ui.horizontal(|ui| {
                    if !opus {
                        ui.label(
                            egui::RichText::new(icons::FILE_AUDIO)
                                .font(theme::regular(18.0))
                                .color(palette.text_secondary),
                        );
                        ui.label(
                            egui::RichText::new(sooth_api::file_name(path))
                                .font(theme::medium(13.0))
                                .color(palette.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::Button::new(t("media.open_in_player"))
                                .icon(icons::ARROW_SQUARE_OUT)
                                .small()
                                .show(ui)
                                .clicked()
                            {
                                open_external(path);
                            }
                        });
                        return;
                    }
                    self.request_peaks(key, path);
                    let playing = self.player.as_ref().is_some_and(|(k, p)| k == key && p.is_playing());
                    let icon = if playing { icons::PAUSE } else { icons::PLAY };
                    if widgets::round_button(
                        ui,
                        icon,
                        30.0,
                        palette.accent,
                        Color32::WHITE,
                        if playing { t("media.pause") } else { t("media.play") },
                    )
                    .clicked()
                    {
                        self.toggle_play(key, path);
                    }
                    let (position, duration) = match &self.player {
                        Some((k, p)) if k == key => (p.position(), p.duration()),
                        _ => (0.0, 0.0),
                    };
                    let progress = if duration > 0.0 {
                        (position / duration) as f32
                    } else {
                        0.0
                    };
                    let peaks = match self.peaks.get(key) {
                        Some(Slot::Ready(p)) => Some(p.clone()),
                        _ => None,
                    };
                    let label = if duration > 0.0 {
                        format!("{} / {}", clock(position), clock(duration))
                    } else {
                        idle_label.to_string()
                    };
                    let galley = widgets::truncated(
                        ui.painter(),
                        &label,
                        theme::mono(11.5),
                        palette.text_secondary,
                        (ui.available_width() * 0.4).max(80.0),
                    );
                    let wave_width = (ui.available_width() - galley.size().x - 16.0).max(60.0);
                    if let Some(fraction) =
                        widgets::waveform(ui, peaks.as_deref().map(Vec::as_slice), progress, wave_width, 30.0)
                    {
                        if !matches!(&self.player, Some((k, _)) if k == key) {
                            self.toggle_play(key, path);
                        }
                        if let Some((_, player)) = &self.player {
                            let total = player.duration();
                            player.seek(total * fraction as f64);
                        }
                    }
                    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(8.0, 0.0), Sense::hover());
                    ui.painter()
                        .galley(pos2(rect.min.x + 8.0, rect.min.y), galley, palette.text_secondary);
                });
            })
            .response
    }

    pub fn image_widget(
        &mut self,
        ui: &mut Ui,
        key: &str,
        path: &Path,
        width: Option<f32>,
        height: Option<f32>,
    ) -> egui::Response {
        let palette = Palette::of(ui.ctx());
        let available = ui.available_width();
        if let Some(texture) = self.image(key, path) {
            let size = texture.size_vec2();
            let target_width = width.unwrap_or(size.x).min(available);
            let mut scale = target_width / size.x.max(1.0);
            if let Some(h) = height
                && width.is_none()
            {
                scale = (h / size.y.max(1.0)).min(available / size.x.max(1.0));
            }
            let display = size * scale;
            let (rect, response) = ui.allocate_exact_size(display, Sense::click());
            let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
            return response;
        }
        let failed = self.image_failed(key);
        let (rect, response) =
            ui.allocate_exact_size(vec2(available.min(width.unwrap_or(320.0)), 80.0), Sense::click());
        ui.painter().rect_filled(rect, 10, palette.fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            if failed {
                format!("{}  {}", icons::IMAGE, sooth_api::file_name(path))
            } else {
                "…".to_string()
            },
            theme::regular(13.0),
            palette.text_secondary,
        );
        response
    }
}
