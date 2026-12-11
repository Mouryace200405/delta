//! A tiny client for a local Ollama server.
//!
//! The app only needs two calls — list the installed models and send a chat
//! turn — so this speaks just enough HTTP/1.1 over `std::net` to avoid pulling
//! in an async runtime. Requests run on a worker thread (see `ui_chat`), so a
//! slow generation never blocks the editor.

use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Host and port of the Ollama server, honouring `OLLAMA_HOST` when it looks
/// like `host:port` or `http://host:port`.
fn server() -> (String, u16) {
    let raw = std::env::var("OLLAMA_HOST").unwrap_or_default();
    let raw = raw.trim();
    if raw.is_empty() {
        return ("127.0.0.1".to_string(), 11434);
    }
    let without_scheme = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw);
    let host_port = without_scheme.trim_end_matches('/');
    if let Some((host, port)) = host_port.rsplit_once(':') {
        if let Ok(port) = port.parse::<u16>() {
            let host = if host.is_empty() || host == "0.0.0.0" {
                "127.0.0.1"
            } else {
                host
            };
            return (host.to_string(), port);
        }
    }
    (host_port.to_string(), 11434)
}

pub fn server_label() -> String {
    let (host, port) = server();
    format!("{host}:{port}")
}

/// How a thinking model should reason: off, on, or one of the named effort
/// levels the model advertises (for example `"low"`, `"max"`).
#[derive(Clone, Debug, PartialEq)]
pub enum Think {
    Off,
    On,
    Level(String),
}

impl Serialize for Think {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Think::Off => serializer.serialize_bool(false),
            Think::On => serializer.serialize_bool(true),
            Think::Level(level) => serializer.serialize_str(level),
        }
    }
}

/// Sampling and context options sent with every chat turn. Fields set to
/// `None` are left for Ollama to decide.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChatOptions {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: u32,
    pub repeat_penalty: f32,
    pub repeat_last_n: i32,
    pub presence_penalty: f32,
    pub frequency_penalty: f32,
    pub num_ctx: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_predict: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    /// `None` keeps the model's own default; see `Think`. This travels beside
    /// `options` in the request, not inside it, so it is skipped here and
    /// added by `request_body`.
    #[serde(skip_serializing)]
    pub think: Option<Think>,
}

/// A finished chat turn, with the token accounting Ollama reports on the last
/// line of a streamed reply.
#[derive(Clone, Debug, Default)]
pub struct ChatReply {
    pub text: String,
    /// The reasoning trace, when the model thought before answering.
    pub thinking: String,
    /// Set when the client-side reasoning budget ran out before the answer,
    /// so the caller can ask again with thinking disabled.
    pub budget_exhausted: bool,
    pub prompt_tokens: Option<u64>,
    pub eval_tokens: Option<u64>,
    pub total_seconds: Option<f32>,
    pub eval_seconds: Option<f32>,
}

/// One piece of a streamed reply: reasoning text, or answer text.
pub enum Chunk<'a> {
    Thinking(&'a str),
    Text(&'a str),
}

impl ChatReply {
    pub fn tokens_per_second(&self) -> Option<f32> {
        match (self.eval_tokens, self.eval_seconds) {
            (Some(tokens), Some(seconds)) if seconds > 0.0 => {
                Some(tokens as f32 / seconds)
            }
            _ => None,
        }
    }
}

/// What a model advertises about itself, used for the context meter and the
/// reasoning controls.
#[derive(Clone, Debug, Default)]
pub struct ModelInfo {
    pub context_length: Option<u64>,
    pub parameter_size: Option<String>,
    pub capabilities: Vec<String>,
    pub thinking: Option<ThinkingInfo>,
}

/// The thinking controls a model reports in `/api/show`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThinkingInfo {
    /// Named effort levels such as `"low"` or `"max"`.
    pub levels: Vec<String>,
    /// Whether the model accepts a plain on/off switch.
    pub toggle: bool,
    /// The value Ollama uses when the request does not set `think`.
    pub default: Option<Think>,
}

impl ThinkingInfo {
    /// `values: [false]` means the model advertises the capability but cannot
    /// actually think.
    pub fn supports(&self) -> bool {
        self.toggle || !self.levels.is_empty()
    }
}

fn parse_thinking(value: &Value) -> Option<ThinkingInfo> {
    let object = value.as_object()?;
    let mut info = ThinkingInfo::default();
    if let Some(values) = object.get("values").and_then(Value::as_array) {
        for value in values {
            match value {
                Value::String(level) => info.levels.push(level.clone()),
                Value::Bool(true) => info.toggle = true,
                _ => {}
            }
        }
    }
    info.default = object.get("default").and_then(|value| match value {
        Value::Bool(true) => Some(Think::On),
        Value::Bool(false) => Some(Think::Off),
        Value::String(level) => Some(Think::Level(level.clone())),
        _ => None,
    });
    Some(info)
}

/// Read the model's trained context length and parameter count.
pub fn model_info(model: &str) -> Result<ModelInfo, String> {
    let body = serde_json::json!({ "model": model }).to_string();
    let text = request("POST", "/api/show", Some(&body), Duration::from_secs(8))?;
    parse_model_info(&text)
}

fn parse_model_info(text: &str) -> Result<ModelInfo, String> {
    let parsed: Value = serde_json::from_str(text)
        .map_err(|err| format!("Ollama sent an unexpected reply: {err}"))?;
    let context_length = parsed
        .get("model_info")
        .and_then(Value::as_object)
        .and_then(|info| {
            info.get("context_length").and_then(Value::as_u64).or_else(|| {
                info.iter()
                    .find(|(key, _)| key.ends_with(".context_length"))
                    .and_then(|(_, value)| value.as_u64())
            })
        });
    let parameter_size = parsed
        .pointer("/details/parameter_size")
        .and_then(Value::as_str)
        .map(str::to_string);
    let capabilities = parsed
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let thinking = parsed.get("thinking").and_then(parse_thinking);
    Ok(ModelInfo {
        context_length,
        parameter_size,
        capabilities,
        thinking,
    })
}

/// Names of the chat-capable models installed on the server, in Ollama's own
/// order (most recently used first, so the default choice is a familiar one).
pub fn list_models() -> Result<Vec<String>, String> {
    let text = request("GET", "/api/tags", None, Duration::from_secs(6))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|err| format!("Ollama sent an unexpected reply: {err}"))?;
    let models: Vec<String> = parsed
        .get("models")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|model| chat_capable(model))
                .filter_map(|model| model.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(models)
}

/// Embedding-only models appear in `/api/tags` too, but cannot answer a chat.
/// Older servers omit `capabilities`, so an absent list counts as chat-capable.
fn chat_capable(model: &Value) -> bool {
    match model.get("capabilities").and_then(Value::as_array) {
        Some(capabilities) => capabilities
            .iter()
            .any(|capability| capability.as_str() == Some("completion")),
        None => true,
    }
}

/// Stream one chat turn, calling `on_delta` with each new piece of text.
///
/// `messages` is the whole conversation, oldest first, as `(role, text)` pairs.
/// `cancel` is polled between reads, so the Stop button takes effect within a
/// few hundred milliseconds even while the model is silent.
pub fn chat_stream<F>(
    model: &str,
    messages: &[(String, String)],
    options: &ChatOptions,
    // Stop thinking after roughly this many reasoning tokens and let the
    // caller ask for the answer again without thinking.
    reasoning_budget: Option<u32>,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<ChatReply, String>
where
    F: FnMut(Chunk<'_>),
{
    if model.trim().is_empty() {
        return Err("Pick a model first.".to_string());
    }
    let body = request_body(model, messages, options)?;

    let (host, port) = server();
    let mut stream = connect(&host, port)?;
    // Headers can take a while (the model may still be loading), so the short
    // polling timeout is only installed once the body is streaming.
    stream
        .set_read_timeout(Some(Duration::from_secs(300)))
        .map_err(|err| err.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|err| err.to_string())?;

    let head = format!(
        "POST /api/chat HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body.as_bytes()))
        .map_err(|err| format!("sending the request to Ollama failed: {err}"))?;

    let mut reader = BufReader::new(stream);
    let (status, chunked) = read_head(&mut reader)?;
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(400)))
        .map_err(|err| err.to_string())?;
    if status != 200 {
        let mut text = String::new();
        let _ = reader.read_to_string(&mut text);
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| format!("Ollama returned HTTP {status}."));
        return Err(message);
    }

    let mut decoder = BodyDecoder::new(chunked);
    let mut buffer = vec![0u8; 8192];
    let mut full = String::new();
    let mut thinking = String::new();
    let mut budget_hit = false;
    let deadline = Instant::now() + Duration::from_secs(900);

    'stream: loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if Instant::now() > deadline {
            return Err("Ollama took too long to reply.".to_string());
        }
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                decoder.feed(&buffer[..read])?;
                for line in decoder.take_lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let value: Value = serde_json::from_str(&line).map_err(|err| {
                        format!("Ollama sent an unexpected reply: {err}")
                    })?;
                    if let Some(error) = value.get("error").and_then(Value::as_str) {
                        return Err(error.to_string());
                    }
                    if let Some(part) =
                        value.pointer("/message/thinking").and_then(Value::as_str)
                    {
                        if !part.is_empty() {
                            thinking.push_str(part);
                            on_chunk(Chunk::Thinking(part));
                            // Only stop while the model is still reasoning:
                            // once the answer is underway, let it finish.
                            if let Some(budget) = reasoning_budget {
                                if full.is_empty() && estimated_tokens(&thinking) > budget as u64
                                {
                                    budget_hit = true;
                                    break 'stream;
                                }
                            }
                        }
                    }
                    if let Some(content) =
                        value.pointer("/message/content").and_then(Value::as_str)
                    {
                        if !content.is_empty() {
                            full.push_str(content);
                            on_chunk(Chunk::Text(content));
                        }
                    }
                    if value.get("done").and_then(Value::as_bool) == Some(true) {
                        return finish(full, thinking, Some(&value), budget_hit, cancel);
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => return Err(format!("reading from Ollama failed: {err}")),
        }
    }

    finish(full, thinking, None, budget_hit, cancel)
}

/// Cheap reasoning budget accounting: Ollama reports no separate count for
/// thinking tokens, so four characters per token is close enough to stop on.
fn estimated_tokens(text: &str) -> u64 {
    text.chars().count() as u64 / 4 + 1
}

/// The JSON request body, kept separate so the option encoding is testable.
fn request_body(
    model: &str,
    messages: &[(String, String)],
    options: &ChatOptions,
) -> Result<String, String> {
    let turns: Vec<Value> = messages
        .iter()
        .map(|(role, content)| serde_json::json!({ "role": role, "content": content }))
        .collect();
    let mut payload = serde_json::json!({
        "model": model,
        "messages": turns,
        "stream": true,
        "options": options,
    });
    // `think` is a request field, not a model option.
    if let Some(think) = &options.think {
        payload["think"] =
            serde_json::to_value(think).map_err(|err| err.to_string())?;
    }
    serde_json::to_string(&payload).map_err(|err| err.to_string())
}

fn request(
    method: &str,
    path: &str,
    body: Option<&str>,
    read_timeout: Duration,
) -> Result<String, String> {
    let (host, port) = server();
    let address = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|err| format!("Ollama is not reachable at {host}:{port} ({err})"))?
        .next()
        .ok_or_else(|| format!("Ollama is not reachable at {host}:{port}"))?;

    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
        format!("Ollama is not running at {host}:{port}. Start it with `ollama serve`.")
    })?;
    stream
        .set_read_timeout(Some(read_timeout))
        .map_err(|err| err.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|err| err.to_string())?;

    let body = body.unwrap_or("");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body.as_bytes()))
        .map_err(|err| format!("sending the request to Ollama failed: {err}"))?;

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|err| {
        if matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ) {
            "Ollama took too long to reply.".to_string()
        } else {
            format!("reading from Ollama failed: {err}")
        }
    })?;
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<String, String> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "Ollama closed the connection without a reply.".to_string())?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| "Ollama sent a malformed reply.".to_string())?;
    let body = &raw[split + 4..];

    let mut status = 0u16;
    let mut chunked = false;
    for (index, line) in head.split("\r\n").enumerate() {
        if index == 0 {
            status = line
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse().ok())
                .unwrap_or(0);
        } else if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }

    let decoded = if chunked { dechunk(body)? } else { body.to_vec() };
    let text = String::from_utf8_lossy(&decoded).to_string();

    if status != 200 {
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("Ollama returned HTTP {status}."));
        return Err(message);
    }
    Ok(text)
}

/// Decode an HTTP/1.1 chunked body.
fn dechunk(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut rest = data;
    let mut out = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| "Ollama sent a truncated chunked reply.".to_string())?;
        let size_line = std::str::from_utf8(&rest[..line_end])
            .map_err(|_| "Ollama sent a malformed chunk header.".to_string())?;
        let size_text = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| "Ollama sent a malformed chunk size.".to_string())?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size {
            return Err("Ollama sent a truncated chunked reply.".to_string());
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size..];
        if rest.starts_with(b"\r\n") {
            rest = &rest[2..];
        }
    }
    Ok(out)
}

fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|err| format!("Ollama is not reachable at {host}:{port} ({err})"))?
        .next()
        .ok_or_else(|| format!("Ollama is not reachable at {host}:{port}"))?;
    TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
        format!("Ollama is not running at {host}:{port}. Start it with `ollama serve`.")
    })
}

fn finish(
    full: String,
    thinking: String,
    done: Option<&Value>,
    budget_exhausted: bool,
    cancel: &AtomicBool,
) -> Result<ChatReply, String> {
    let mut reply = ChatReply {
        text: full,
        thinking,
        budget_exhausted,
        ..ChatReply::default()
    };
    if let Some(done) = done {
        reply.prompt_tokens = done.get("prompt_eval_count").and_then(Value::as_u64);
        reply.eval_tokens = done.get("eval_count").and_then(Value::as_u64);
        reply.total_seconds = done
            .get("total_duration")
            .and_then(Value::as_u64)
            .map(nanos_to_seconds);
        reply.eval_seconds = done
            .get("eval_duration")
            .and_then(Value::as_u64)
            .map(nanos_to_seconds);
        // The token limit ran out while the model was still reasoning, so
        // there is no answer to show; the caller can ask again without it.
        let out_of_tokens = done.get("done_reason").and_then(Value::as_str) == Some("length");
        if out_of_tokens
            && reply.text.trim().is_empty()
            && !reply.thinking.trim().is_empty()
        {
            reply.budget_exhausted = true;
        }
    }
    if reply.text.trim().is_empty()
        && reply.thinking.trim().is_empty()
        && !cancel.load(Ordering::Relaxed)
    {
        Err("The model returned an empty reply.".to_string())
    } else {
        Ok(reply)
    }
}

fn nanos_to_seconds(nanos: u64) -> f32 {
    nanos as f32 / 1_000_000_000.0
}

/// Read the status line and headers of a response.
fn read_head(reader: &mut BufReader<TcpStream>) -> Result<(u16, bool), String> {
    let mut status = 0u16;
    let mut chunked = false;
    let mut first = true;
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|err| format!("Ollama did not answer: {err}"))?;
        if read == 0 {
            return Err("Ollama closed the connection without a reply.".to_string());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if first {
            status = line
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse().ok())
                .unwrap_or(0);
            first = false;
        } else if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    Ok((status, chunked))
}

/// Decode a streaming body into bytes, and bytes into complete lines. Handles
/// both `Transfer-Encoding: chunked` and a plain connection-close body.
struct BodyDecoder {
    chunked: bool,
    raw: Vec<u8>,
    position: usize,
    decoded: Vec<u8>,
    consumed: usize,
    finished: bool,
}

impl BodyDecoder {
    fn new(chunked: bool) -> Self {
        Self {
            chunked,
            raw: Vec::new(),
            position: 0,
            decoded: Vec::new(),
            consumed: 0,
            finished: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !self.chunked {
            self.decoded.extend_from_slice(bytes);
            return Ok(());
        }
        self.raw.extend_from_slice(bytes);
        loop {
            if self.finished {
                break;
            }
            let Some(offset) = find(&self.raw[self.position..], b"\r\n") else {
                break;
            };
            let line_end = self.position + offset;
            let size_line = String::from_utf8_lossy(&self.raw[self.position..line_end]);
            let size_text = size_line
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            let size = usize::from_str_radix(&size_text, 16).map_err(|_| {
                "Ollama sent a malformed chunked reply.".to_string()
            })?;
            let data_start = line_end + 2;
            if size == 0 {
                self.finished = true;
                break;
            }
            if self.raw.len() < data_start + size + 2 {
                break;
            }
            self.decoded
                .extend_from_slice(&self.raw[data_start..data_start + size]);
            self.position = data_start + size + 2;
        }
        Ok(())
    }

    fn take_lines(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        while let Some(offset) = find(&self.decoded[self.consumed..], b"\n") {
            let end = self.consumed + offset;
            let line = String::from_utf8_lossy(&self.decoded[self.consumed..end])
                .trim_end_matches('\r')
                .to_string();
            lines.push(line);
            self.consumed = end + 1;
        }
        if self.consumed > 4096 && self.consumed == self.decoded.len() {
            self.decoded.clear();
            self.consumed = 0;
        }
        lines
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_bodies_are_joined() {
        let body = b"4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(String::from_utf8(dechunk(body).unwrap()).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn content_length_replies_keep_their_json() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n{\"ok\":1}\n";
        assert_eq!(parse_response(raw).unwrap(), "{\"ok\":1}\n");
    }

    #[test]
    fn errors_expose_the_server_message() {
        let raw = b"HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 28\r\n\r\n{\"error\":\"model not found\"}\n";
        assert_eq!(parse_response(raw).unwrap_err(), "model not found");
    }

    #[test]
    fn default_server_is_loopback() {
        std::env::remove_var("OLLAMA_HOST");
        assert_eq!(server(), ("127.0.0.1".to_string(), 11434));
    }

    #[test]
    fn embedding_models_are_not_offered_for_chat() {
        let chat = serde_json::json!({"name": "llama3.2", "capabilities": ["completion", "tools"]});
        let embedding = serde_json::json!({"name": "bge-m3", "capabilities": ["embedding"]});
        let legacy = serde_json::json!({"name": "older"});
        assert!(chat_capable(&chat));
        assert!(!chat_capable(&embedding));
        assert!(chat_capable(&legacy));
    }

    #[test]
    fn streaming_chunks_split_at_any_byte_still_produce_whole_lines() {
        let mut decoder = BodyDecoder::new(true);
        // Two chunks, fed one byte at a time so both the chunk headers and the
        // JSON lines are split mid-stream.
        let body = b"8\r\n{\"a\":1}\n\r\n8\r\n{\"b\":2}\n\r\n0\r\n\r\n";
        for byte in body {
            decoder.feed(&[*byte]).unwrap();
        }
        assert_eq!(decoder.take_lines(), vec!["{\"a\":1}".to_string(), "{\"b\":2}".to_string()]);
    }

    #[test]
    fn plain_streaming_bodies_are_decoded_too() {
        let mut decoder = BodyDecoder::new(false);
        decoder.feed(b"{\"x\":1}\n{\"y\":2}\n").unwrap();
        assert_eq!(decoder.take_lines().len(), 2);
    }

    fn sample_options() -> ChatOptions {
        ChatOptions {
            temperature: 0.4,
            top_p: 0.8,
            top_k: 20,
            repeat_penalty: 1.2,
            repeat_last_n: 128,
            presence_penalty: 0.1,
            frequency_penalty: 0.2,
            num_ctx: 8192,
            num_predict: None,
            seed: None,
            think: None,
        }
    }

    #[test]
    fn chat_payload_carries_sampling_and_context_options() {
        let messages = vec![("user".to_string(), "hi".to_string())];
        let body = request_body("llama3.2", &messages, &sample_options()).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["stream"], true);
        assert_eq!(value["messages"][0]["content"], "hi");
        assert_eq!(value["options"]["temperature"].as_f64().unwrap() as f32, 0.4);
        assert_eq!(value["options"]["top_k"], 20);
        assert_eq!(value["options"]["num_ctx"], 8192);
        assert!(value["options"].get("seed").is_none());
        assert!(value["options"].get("num_predict").is_none());
        assert!(value["options"].get("think").is_none());
    }

    #[test]
    fn thinking_is_sent_as_a_bool_or_a_level() {
        let mut options = sample_options();
        options.think = Some(Think::On);
        let body = request_body("m", &[], &options).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["think"], true);
        assert!(value["options"].get("think").is_none());

        options.think = Some(Think::Off);
        let body = request_body("m", &[], &options).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["think"], false);

        options.think = Some(Think::Level("high".to_string()));
        let body = request_body("m", &[], &options).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["think"], "high");
    }

    #[test]
    fn thinking_metadata_reports_switches_and_levels() {
        let toggle = serde_json::json!({
            "thinking": { "values": [false, true], "default": true }
        });
        let info = parse_thinking(&toggle["thinking"]).unwrap();
        assert!(info.supports());
        assert!(info.levels.is_empty());
        assert_eq!(info.default, Some(Think::On));

        let levels = serde_json::json!({
            "thinking": { "values": ["low", "medium", "high"], "default": "medium" }
        });
        let info = parse_thinking(&levels["thinking"]).unwrap();
        assert!(info.supports());
        assert_eq!(info.levels, vec!["low", "medium", "high"]);
        assert_eq!(info.default, Some(Think::Level("medium".to_string())));

        let disabled = serde_json::json!({ "thinking": { "values": [false], "default": false } });
        let info = parse_thinking(&disabled["thinking"]).unwrap();
        assert!(!info.supports());
    }

    #[test]
    fn optional_generation_fields_are_sent_when_set() {
        let mut options = sample_options();
        options.num_predict = Some(256);
        options.seed = Some(7);
        let body = request_body("m", &[], &options).unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["options"]["num_predict"], 256);
        assert_eq!(value["options"]["seed"], 7);
    }

    #[test]
    fn the_final_line_reports_context_and_speed() {
        let done = serde_json::json!({
            "done": true,
            "prompt_eval_count": 512,
            "eval_count": 128,
            "total_duration": 4_000_000_000u64,
            "eval_duration": 2_000_000_000u64,
        });
        let cancel = AtomicBool::new(false);
        let reply = finish("hello".to_string(), String::new(), Some(&done), false, &cancel).unwrap();
        assert_eq!(reply.text, "hello");
        assert_eq!(reply.prompt_tokens, Some(512));
        assert_eq!(reply.eval_tokens, Some(128));
        assert_eq!(reply.total_seconds, Some(4.0));
        assert_eq!(reply.tokens_per_second(), Some(64.0));
    }

    #[test]
    fn reasoning_that_uses_up_max_tokens_asks_for_another_pass() {
        let done = serde_json::json!({
            "done": true,
            "done_reason": "length",
            "eval_count": 60,
        });
        let cancel = AtomicBool::new(false);
        let reply = finish(
            String::new(),
            "still reasoning".to_string(),
            Some(&done),
            false,
            &cancel,
        )
        .unwrap();
        assert!(reply.budget_exhausted);

        let stopped = serde_json::json!({ "done": true, "done_reason": "stop" });
        let reply = finish(
            String::new(),
            "still reasoning".to_string(),
            Some(&stopped),
            false,
            &cancel,
        )
        .unwrap();
        assert!(!reply.budget_exhausted);
    }

    #[test]
    fn a_budget_stop_keeps_the_partial_reasoning() {
        let cancel = AtomicBool::new(false);
        let reply =
            finish(String::new(), "thinking so far".to_string(), None, true, &cancel).unwrap();
        assert!(reply.budget_exhausted);
        assert!(reply.text.is_empty());
        assert_eq!(reply.thinking, "thinking so far");
        assert_eq!(estimated_tokens("abcd"), 2);
    }

    #[test]
    fn model_info_uses_the_architecture_context_length() {
        let text = r#"{
            "details": { "parameter_size": "1.7B" },
            "model_info": { "general.architecture": "lfm2", "lfm2.context_length": 32768 }
        }"#;
        let info = parse_model_info(text).unwrap();
        assert_eq!(info.context_length, Some(32_768));
        assert_eq!(info.parameter_size.as_deref(), Some("1.7B"));
        assert!(info.thinking.is_none());
    }

    #[test]
    fn model_info_reads_capabilities_and_thinking() {
        let text = r#"{
            "capabilities": ["completion", "tools", "thinking"],
            "thinking": { "values": [true], "default": true }
        }"#;
        let info = parse_model_info(text).unwrap();
        assert_eq!(info.capabilities.len(), 3);
        assert!(info.thinking.unwrap().supports());
    }
}
