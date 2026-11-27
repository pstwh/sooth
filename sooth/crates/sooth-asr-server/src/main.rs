mod decode;
mod llama;
mod multipart;
mod vad;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use llama::{Llama, LlamaConfig};

struct Options {
    host: String,
    port: u16,
    model: String,
    language: String,
    llama: LlamaConfig,
    startup_timeout: Duration,
    exit_on_stdin_eof: bool,
}

fn usage() -> ! {
    eprintln!(
        "sooth-asr-server: Qwen3-ASR transcription server (llama.cpp)\n\n\
         usage: sooth-asr-server [flags]\n\
         \x20 -host <addr>           bind address (default 0.0.0.0)\n\
         \x20 -port <n>              API port (default 8765)\n\
         \x20 -model <hf-ref>        GGUF reference for llama-server -hf (default ggml-org/Qwen3-ASR-1.7B-GGUF:Q8_0)\n\
         \x20 -lang <code>           default language hint, empty = auto\n\
         \x20 -llama-bin <path>      llama-server binary (default llama-server)\n\
         \x20 -llama-port <n>        internal llama-server port (default 18089)\n\
         \x20 -llama-url <url>       reuse a running llama-server instead of spawning one\n\
         \x20 -ngl <n>               GPU layers (default 999)\n\
         \x20 -ctx <n>               context size (default 8192)\n\
         \x20 -startup-timeout <s>   seconds to wait for llama-server (default 1800)\n\
         \x20 -exit-on-stdin-eof     stop when stdin closes (used when launched by the app)"
    );
    std::process::exit(2)
}

fn parse_options() -> Options {
    let mut options = Options {
        host: "0.0.0.0".into(),
        port: 8765,
        model: "ggml-org/Qwen3-ASR-1.7B-GGUF:Q8_0".into(),
        language: String::new(),
        llama: LlamaConfig {
            bin_path: "llama-server".into(),
            model: String::new(),
            ngl: 999,
            port: 18089,
            ctx_size: 8192,
            url: None,
        },
        startup_timeout: Duration::from_secs(1800),
        exit_on_stdin_eof: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let name = flag.trim_start_matches('-');
        if name == "h" || name == "help" {
            usage();
        }
        if name == "exit-on-stdin-eof" {
            options.exit_on_stdin_eof = true;
            continue;
        }
        let (name, inline) = match name.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (name.to_string(), None),
        };
        let value = inline.or_else(|| args.next()).unwrap_or_else(|| usage());
        let number = |v: &str| v.parse::<u64>().unwrap_or_else(|_| usage());
        match name.as_str() {
            "host" => options.host = value,
            "port" => options.port = number(&value) as u16,
            "model" => options.model = value,
            "lang" => options.language = value,
            "llama-bin" => options.llama.bin_path = value,
            "llama-port" => options.llama.port = number(&value) as u16,
            "llama-url" => options.llama.url = Some(value).filter(|v| !v.is_empty()),
            "ngl" => options.llama.ngl = number(&value) as i64,
            "ctx" => options.llama.ctx_size = number(&value) as i64,
            "startup-timeout" => options.startup_timeout = Duration::from_secs(number(&value)),
            _ => usage(),
        }
    }
    options.llama.model = options.model.clone();
    options
}

#[derive(Serialize)]
struct ChunkOut {
    timestamp: [f64; 2],
    text: String,
}

#[derive(Serialize)]
struct ResultOut {
    text: String,
    chunks: Vec<ChunkOut>,
    audio_duration_s: f64,
    processing_time_s: f64,
    realtime_factor: f64,
    model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    language: String,
}

struct AppState {
    llama: Llama,
    model: String,
    default_language: String,
    busy: Mutex<()>,
}

fn json_response(request: Request, status: u16, body: serde_json::Value) {
    let header = Header::from_bytes("Content-Type", "application/json").expect("static header");
    let response = Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(header);
    let _ = request.respond(response);
}

fn clean_asr_text(raw: &str) -> (String, String) {
    const MARKER: &str = "<asr_text>";
    let (text, language) = match raw.find(MARKER) {
        Some(index) => {
            let header = raw[..index].trim();
            (
                &raw[index + MARKER.len()..],
                header.trim_start_matches("language").trim().to_string(),
            )
        }
        None => (raw, String::new()),
    };
    let text = text.trim().trim_end_matches("</asr_text>").trim().to_string();
    (text, language)
}

fn handle_transcribe(state: &AppState, mut request: Request) {
    let started = Instant::now();
    let content_type = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();
    let query_language = request
        .url()
        .split_once('?')
        .and_then(|(_, q)| {
            q.split('&')
                .find_map(|kv| kv.strip_prefix("language=").map(str::to_string))
        })
        .unwrap_or_default();
    let mut body = Vec::new();
    if let Err(err) = request.as_reader().read_to_end(&mut body) {
        return json_response(request, 400, json!({"error": format!("read body: {err}")}));
    }
    let Some(form) = multipart::parse(&content_type, &body) else {
        return json_response(request, 400, json!({"error": "invalid multipart form"}));
    };
    let Some(file) = form.iter().find(|p| p.name == "file") else {
        return json_response(request, 400, json!({"error": "missing file field"}));
    };
    let mut language = form
        .iter()
        .find(|p| p.name == "language")
        .map(|p| String::from_utf8_lossy(&p.data).trim().to_string())
        .unwrap_or_default();
    if language.is_empty() {
        language = query_language;
    }
    if language.is_empty() {
        language = state.default_language.clone();
    }

    let samples = match decode::decode_to_mono_16k(&file.data, file.filename.as_deref()) {
        Ok(samples) => samples,
        Err(err) => return json_response(request, 400, json!({"error": format!("audio decode failed: {err}")})),
    };
    let duration = samples.len() as f64 / decode::TARGET_RATE as f64;
    eprintln!(
        "[asr] transcribe {}: {duration:.1}s of audio",
        file.filename.as_deref().unwrap_or("audio")
    );
    let segments = vad::split_segments(&samples);
    if segments.is_empty() {
        return json_response(request, 400, json!({"error": "empty audio"}));
    }

    let _guard = state.busy.lock().unwrap_or_else(|e| e.into_inner());
    let mut text = String::new();
    let mut detected = String::new();
    let mut chunks = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let wav = decode::encode_wav_16k_mono(segment.samples);
        let raw = match state.llama.transcribe_wav(&wav, &language) {
            Ok(raw) => raw,
            Err(err) => {
                return json_response(
                    request,
                    502,
                    json!({"error": format!("segment {}/{} failed: {err}", index + 1, segments.len())}),
                );
            }
        };
        let (segment_text, segment_language) = clean_asr_text(&raw);
        if detected.is_empty() && !segment_language.is_empty() {
            detected = segment_language;
        }
        eprintln!(
            "[asr] segment {}/{} [{:.1}s-{:.1}s]: {} chars",
            index + 1,
            segments.len(),
            segment.start_s,
            segment.end_s,
            segment_text.len()
        );
        if segment_text.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&segment_text);
        chunks.push(ChunkOut {
            timestamp: [segment.start_s, segment.end_s],
            text: segment_text,
        });
    }
    let elapsed = started.elapsed().as_secs_f64();
    let result = ResultOut {
        text,
        chunks,
        audio_duration_s: duration,
        processing_time_s: elapsed,
        realtime_factor: if elapsed > 0.0 { duration / elapsed } else { 0.0 },
        model: state.model.clone(),
        language: if language.is_empty() { detected } else { language },
    };
    eprintln!(
        "[asr] done: {duration:.1}s audio in {elapsed:.1}s ({:.1}x realtime)",
        result.realtime_factor
    );
    json_response(request, 200, serde_json::to_value(result).unwrap_or_default());
}

fn handle(state: &AppState, request: Request) {
    let path = request.url().split('?').next().unwrap_or("").to_string();
    match (request.method(), path.as_str()) {
        (Method::Get, "/health") => {
            if state.llama.healthy() {
                json_response(request, 200, json!({"status": "ok", "model": state.model}));
            } else {
                json_response(
                    request,
                    503,
                    json!({"status": "error", "detail": "llama-server not ready"}),
                );
            }
        }
        (Method::Post, "/transcribe") | (Method::Post, "/v1/audio/transcriptions") => handle_transcribe(state, request),
        _ => json_response(request, 404, json!({"error": "not found"})),
    }
}

fn main() {
    let options = parse_options();
    let mut llama = Llama::new(options.llama.clone());
    if let Err(err) = llama.start() {
        eprintln!("[asr] {err}");
        std::process::exit(1);
    }
    if options.exit_on_stdin_eof {
        let child = llama.child_handle();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            eprintln!("[asr] stdin closed, shutting down");
            child.stop();
            std::process::exit(0);
        });
    }
    if !llama.external() {
        eprintln!(
            "[asr] waiting for llama-server (model {}, first run downloads the GGUF)...",
            options.model
        );
    }
    if let Err(err) = llama.wait_ready(options.startup_timeout) {
        eprintln!("[asr] {err}");
        llama.stop();
        std::process::exit(1);
    }
    eprintln!("[asr] llama-server ready");

    let address = format!("{}:{}", options.host, options.port);
    let server = match Server::http(&address) {
        Ok(server) => server,
        Err(err) => {
            eprintln!("[asr] cannot bind {address}: {err}");
            llama.stop();
            std::process::exit(1);
        }
    };
    let state = Arc::new(AppState {
        llama,
        model: options.model,
        default_language: options.language,
        busy: Mutex::new(()),
    });
    eprintln!("[asr] sooth-asr-server listening on {address} (POST /transcribe, GET /health)");
    for request in server.incoming_requests() {
        let state = Arc::clone(&state);
        std::thread::spawn(move || handle(&state, request));
    }
}
