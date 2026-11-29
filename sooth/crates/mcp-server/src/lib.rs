use std::io::{BufRead, Write};
use std::sync::Arc;

use serde_json::{Value, json};
use tiny_http::{Header, Method, Response, Server};

const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub struct ServerInfo {
    pub name: &'static str,
    pub title: &'static str,
    pub version: &'static str,
    pub instructions: String,
}

pub enum ToolError {
    Unknown,
    Failed(String),
}

impl<E: std::fmt::Display> From<E> for ToolError {
    fn from(err: E) -> Self {
        ToolError::Failed(err.to_string())
    }
}

pub type ToolResult = Result<Value, ToolError>;

const IMAGE_KEY: &str = "__mcp_image";
const RAW_KEY: &str = "__mcp_raw";

pub fn raw_result(result: Value) -> Value {
    json!({ RAW_KEY: result })
}

pub fn with_image(mut value: Value, data_base64: String, mime_type: &str) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert(IMAGE_KEY.into(), json!({"data": data_base64, "mimeType": mime_type}));
    }
    value
}

fn tool_content(mut value: Value) -> Value {
    if let Some(raw) = value
        .as_object_mut()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.remove(RAW_KEY))
    {
        return raw;
    }
    let image = value.as_object_mut().and_then(|object| object.remove(IMAGE_KEY));
    let structured = if value.is_object() {
        value
    } else {
        json!({"result": value})
    };
    let text = serde_json::to_string_pretty(&structured).unwrap_or_default();
    let mut content = Vec::new();
    if let Some(image) = image {
        content.push(json!({"type": "image", "data": image["data"], "mimeType": image["mimeType"]}));
    }
    content.push(json!({"type": "text", "text": text}));
    json!({"content": content, "structuredContent": structured, "isError": false})
}

pub trait Handler {
    fn info(&self) -> ServerInfo;
    fn tools(&self) -> Vec<Value>;
    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult;
}

pub fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required}
    })
}

pub fn parse_error(message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {message}")}})
}

fn reply(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

pub fn handle(handler: &mut dyn Handler, message: Value) -> Option<Value> {
    let method = message.get("method").and_then(Value::as_str)?.to_string();
    let id = message.get("id").cloned()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method.as_str() {
        "initialize" => {
            let info = handler.info();
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let version = SUPPORTED_VERSIONS
                .iter()
                .find(|v| **v == requested)
                .copied()
                .unwrap_or(SUPPORTED_VERSIONS[0]);
            reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": info.name, "title": info.title, "version": info.version},
                    "instructions": info.instructions
                }),
            )
        }
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({"tools": handler.tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match handler.call(name, &arguments) {
                Ok(value) => reply(id, tool_content(value)),
                Err(ToolError::Unknown) => error(id, -32602, &format!("unknown tool: {name}")),
                Err(ToolError::Failed(message)) => reply(
                    id,
                    json!({"content": [{"type": "text", "text": message}], "isError": true}),
                ),
            }
        }
        "resources/list" => reply(id, json!({"resources": []})),
        "prompts/list" => reply(id, json!({"prompts": []})),
        _ => error(id, -32601, &format!("method not found: {method}")),
    })
}

pub fn serve_stdio(handler: &mut dyn Handler) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(handler, message),
            Err(err) => Some(parse_error(&err.to_string())),
        };
        if let Some(response) = response {
            let _ = writeln!(stdout, "{response}");
            let _ = stdout.flush();
        }
    }
}

pub fn serve_http<H, F>(address: &str, factory: F) -> Result<(), String>
where
    H: Handler,
    F: Fn() -> Result<H, String> + Send + Sync + 'static,
{
    let server = Server::http(address).map_err(|err| format!("cannot bind {address}: {err}"))?;
    let factory = Arc::new(factory);
    eprintln!("listening on http://{address}/mcp");
    for mut request in server.incoming_requests() {
        let factory = factory.clone();
        std::thread::spawn(move || {
            let path = request
                .url()
                .split('?')
                .next()
                .unwrap_or("")
                .trim_end_matches('/')
                .to_string();
            if path != "/mcp" {
                let _ = request.respond(Response::from_string("not found").with_status_code(404));
                return;
            }
            if *request.method() != Method::Post {
                let _ = request.respond(Response::from_string("method not allowed").with_status_code(405));
                return;
            }
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                let _ = request.respond(Response::from_string("bad request").with_status_code(400));
                return;
            }
            let mut handler = match factory() {
                Ok(handler) => handler,
                Err(err) => {
                    let _ = request.respond(Response::from_string(err).with_status_code(500));
                    return;
                }
            };
            let reply = match serde_json::from_str::<Value>(&body) {
                Ok(Value::Array(batch)) => {
                    let replies: Vec<Value> = batch.into_iter().filter_map(|m| handle(&mut handler, m)).collect();
                    (!replies.is_empty()).then_some(Value::Array(replies))
                }
                Ok(message) => handle(&mut handler, message),
                Err(err) => Some(parse_error(&err.to_string())),
            };
            let json = Header::from_bytes("Content-Type", "application/json").expect("static header");
            let response = match reply {
                Some(value) => Response::from_string(value.to_string()).with_header(json),
                None => Response::from_string("").with_status_code(202),
            };
            let _ = request.respond(response);
        });
    }
    Ok(())
}

pub fn int(args: &Value, key: &str) -> Result<i64, ToolError> {
    args.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| ToolError::Failed(format!("missing integer argument {key}")))
}

pub fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Failed(format!("missing string argument {key}")))
}

pub fn flag(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_results_carry_an_image_block_and_structured_metadata() {
        let result = tool_content(with_image(json!({"frame_id": 7}), "QUJD".into(), "image/webp"));
        assert_eq!(result["content"][0]["type"], "image");
        assert_eq!(result["content"][0]["data"], "QUJD");
        assert_eq!(result["content"][0]["mimeType"], "image/webp");
        assert_eq!(result["content"][1]["type"], "text");
        assert_eq!(result["structuredContent"], json!({"frame_id": 7}));
        let raw = json!({"content": [{"type": "text", "text": "x"}], "isError": true});
        assert_eq!(tool_content(raw_result(raw.clone())), raw);
        let plain = tool_content(json!([1, 2]));
        assert_eq!(plain["content"].as_array().map(Vec::len), Some(1));
        assert_eq!(plain["structuredContent"], json!({"result": [1, 2]}));
    }
}
