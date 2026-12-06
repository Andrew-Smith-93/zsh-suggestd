use std::collections::HashMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::model::{sanitize_command_line, sanitize_field, strip_ansi_escapes};
use crate::server::private_runtime_dir;

const MAX_CONFIG_BYTES: u64 = 65_536;
const MAX_HTTP_RESP_BYTES: usize = 1_048_576;
const MAX_JSON_DEPTH: usize = 64;
static AI_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiResult {
    pub cmd: String,
    pub summary: String,
    pub steps: Vec<(String, String)>,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiStatus {
    Idle,
    Loading { prompt: String, label: String, tick: u8 },
    Ready(AiResult),
    Error(String),
    Unconfigured,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiProvider {
    Ollama {
        host_port: String,
        model: String,
        use_https: bool,
    },
    OpenAiCompat {
        name: &'static str,
        url: String,
        api_key: String,
        model: String,
    },
    Gemini {
        api_key: String,
        model: String,
    },
    Anthropic {
        api_key: String,
        model: String,
    },
    Unconfigured,
}

impl AiProvider {
    pub fn badge(&self) -> String {
        match self {
            AiProvider::Ollama { model, .. } => format!("Ollama · {model}"),
            AiProvider::OpenAiCompat { name, model, .. } => format!("{name} · {model}"),
            AiProvider::Gemini { model, .. } => format!("Gemini · {model}"),
            AiProvider::Anthropic { model, .. } => format!("Anthropic · {model}"),
            AiProvider::Unconfigured => "Not configured".to_string(),
        }
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn has_ctrl_or_newline(s: &str) -> bool {
    s.chars().any(|c| c.is_control() || matches!(c, '\r' | '\n' | '\0'))
}

fn has_curl_cfg_unsafe(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() || matches!(c, '\r' | '\n' | '\0' | '"' | '\\'))
}

pub fn is_loopback_host_port(hp: &str) -> bool {
    let trimmed = hp.trim();
    if trimmed.is_empty()
        || has_ctrl_or_newline(trimmed)
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.contains('@')
        || trimmed.contains('/')
    {
        return false;
    }
    let host = if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((h, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        }
        h
    } else if trimmed.matches(':').count() == 1 {
        let Some((h, port)) = trimmed.split_once(':') else {
            return false;
        };
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        h
    } else {
        trimmed
    };

    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn is_safe_model_path_segment(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 128
        && !model.contains("..")
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

fn validate_https_url(url: &str) -> Result<(), String> {
    if has_curl_cfg_unsafe(url) || url.chars().any(char::is_whitespace) {
        return Err("AI URL contains disallowed control, quote, or escape characters".to_string());
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("Remote AI endpoint must use https://".to_string());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("Invalid https:// AI URL host".to_string());
    }
    Ok(())
}

pub fn load_config_map() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(cfg_dir) = crate::server::xdg_config_dir() else {
        return map;
    };
    let mut path = None;
    for fname in ["config", "ai.conf"] {
        let candidate = cfg_dir.join("zsh-suggestd").join(fname);
        if let Ok(m) = fs::metadata(&candidate) {
            if m.is_file() {
                path = Some(candidate);
                break;
            }
        }
    }
    let Some(path) = path else {
        return map;
    };
    let Ok(file) = File::open(&path) else {
        return map;
    };
    let Ok(fd_meta) = file.metadata() else {
        return map;
    };
    if !fd_meta.is_file() {
        return map;
    }
    let mut contents = String::new();
    if file.take(MAX_CONFIG_BYTES).read_to_string(&mut contents).is_err() {
        return map;
    }
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_string();
            let val = v
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            if !key.is_empty()
                && !val.is_empty()
                && !has_ctrl_or_newline(&key)
                && !has_ctrl_or_newline(&val)
            {
                map.insert(key, val);
            }
        }
    }
    map
}

pub fn parse_ollama_url(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_ctrl_or_newline(trimmed) {
        return ("127.0.0.1:11434".to_string(), false);
    }
    let is_https = trimmed.starts_with("https://");
    let default_port = if is_https { "443" } else { "11434" };
    let no_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let authority = no_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_only = authority.rsplit('@').next().unwrap_or("");
    let hp = if host_only.is_empty() || host_only.chars().any(char::is_whitespace) {
        "127.0.0.1:11434".to_string()
    } else if host_only.starts_with('[') {
        if host_only.contains("]:") {
            host_only.to_string()
        } else {
            format!("{host_only}:{default_port}")
        }
    } else if host_only.contains(':') {
        host_only.to_string()
    } else {
        format!("{host_only}:{default_port}")
    };
    (hp, is_https)
}

pub fn normalize_ollama_host(raw: &str) -> String {
    parse_ollama_url(raw).0
}

fn connect_tcp(host_port: &str, connect_ms: u64, read_secs: u64) -> Result<TcpStream, String> {
    if !is_loopback_host_port(host_port) {
        return Err(
            "Refusing plaintext HTTP to non-loopback AI host; use https://".to_string(),
        );
    }
    let addrs: Vec<SocketAddr> = host_port
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve {host_port}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("No address for {host_port}"));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(connect_ms)) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(read_secs)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(format!(
        "Cannot connect to {host_port}: {}",
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "connection failed".to_string())
    ))
}

fn tcp_http_request(
    host_port: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    extra_headers: &[(&str, &str)],
    connect_ms: u64,
    read_secs: u64,
) -> Result<(u16, String), String> {
    if !method.chars().all(|c| c.is_ascii_uppercase()) {
        return Err("Invalid HTTP method".to_string());
    }
    if !path.starts_with('/') || has_ctrl_or_newline(path) || path.chars().any(char::is_whitespace) {
        return Err("Invalid HTTP request path".to_string());
    }
    for (hk, hv) in extra_headers {
        if has_ctrl_or_newline(hk) || has_ctrl_or_newline(hv) || hk.contains(':') {
            return Err("Invalid HTTP header".to_string());
        }
    }

    let mut stream = connect_tcp(host_port, connect_ms, read_secs)?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n");
    for (hk, hv) in extra_headers {
        req.push_str(&format!("{hk}: {hv}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        ));
    } else {
        req.push_str("\r\n");
    }

    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("Write failed: {e}"))?;

    let mut raw = Vec::with_capacity(4096);
    (&stream)
        .take((MAX_HTTP_RESP_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Read timed out or failed: {e}"))?;
    if raw.len() > MAX_HTTP_RESP_BYTES {
        return Err("AI HTTP response exceeded maximum size".to_string());
    }

    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Invalid HTTP response".to_string())?;
    let headers = String::from_utf8_lossy(&raw[..split_pos]);
    let status = headers
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let raw_body = &raw[split_pos + 4..];
    let is_chunked = headers
        .lines()
        .any(|l| l.to_ascii_lowercase().contains("transfer-encoding: chunked"));
    let decoded = if is_chunked {
        decode_chunked(raw_body)
    } else {
        String::from_utf8_lossy(raw_body).to_string()
    };
    Ok((status, decoded))
}

fn https_post_via_curl(
    url: &str,
    headers: &[(&str, &str)],
    json_body: &str,
) -> Result<(u16, String), String> {
    validate_https_url(url)?;
    for (hk, hv) in headers {
        if hk.is_empty()
            || has_curl_cfg_unsafe(hk)
            || has_curl_cfg_unsafe(hv)
            || hk.contains(':')
            || hk.chars().any(char::is_whitespace)
        {
            return Err("AI header contains disallowed control, quote, or escape characters".to_string());
        }
    }

    // Write URL + auth headers into a 0600 file inside a verified 0700 dir so secrets never appear in argv.
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = AI_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_dir = private_runtime_dir()?;
    let cfg_path = base_dir.join(format!("zsh-suggestd-ai-{}-{ts}-{seq}.cfg", std::process::id()));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&cfg_path)
        .map_err(|e| format!("Failed creating curl config: {e}"))?;
    let _guard = TempFileGuard(cfg_path.clone());

    writeln!(f, "url = \"{url}\"").map_err(|e| e.to_string())?;
    writeln!(f, "header = \"Content-Type: application/json\"").map_err(|e| e.to_string())?;
    for (hk, hv) in headers {
        writeln!(f, "header = \"{hk}: {hv}\"").map_err(|e| e.to_string())?;
    }
    writeln!(f, "write-out = \"\\n__HTTP_CODE:%{{http_code}}\"").map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    let mut child = Command::new("curl")
        .arg("-sS")
        .arg("--proto")
        .arg("=https")
        .arg("--proto-redir")
        .arg("=https")
        .arg("--max-redirs")
        .arg("0")
        .arg("--max-time")
        .arg("25")
        .arg("--max-filesize")
        .arg(MAX_HTTP_RESP_BYTES.to_string())
        .arg("-K")
        .arg(&cfg_path)
        .arg("-d")
        .arg("@-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to run curl (install curl for HTTPS APIs): {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(json_body.as_bytes());
    }
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let h_out = stdout_pipe.map(|s| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.take((MAX_HTTP_RESP_BYTES + 256) as u64).read_to_end(&mut buf);
            buf
        })
    });
    let h_err = stderr_pipe.map(|s| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.take(16_384).read_to_end(&mut buf);
            buf
        })
    });
    let status = child
        .wait()
        .map_err(|e| format!("curl failed: {e}"))?;
    let stdout_bytes = h_out.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr_bytes = h_err.and_then(|h| h.join().ok()).unwrap_or_default();

    if !status.success() && stdout_bytes.is_empty() {
        let err = sanitize_field(&String::from_utf8_lossy(&stderr_bytes));
        return Err(if err.is_empty() {
            "HTTPS request failed".to_string()
        } else {
            err
        });
    }

    let stdout_s = String::from_utf8_lossy(&stdout_bytes);
    if let Some((body_part, code_part)) = stdout_s.rsplit_once("\n__HTTP_CODE:") {
        let code = code_part.trim().parse::<u16>().unwrap_or(0);
        Ok((code, body_part.to_string()))
    } else {
        Ok((200, stdout_s.to_string()))
    }
}

pub fn decode_chunked(data: &[u8]) -> String {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0usize;
    while i < data.len() {
        let Some(rel_end) = data[i..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&data[i..i + rel_end]);
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(sz) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        i += rel_end + 2;
        if sz == 0 {
            break;
        }
        let end = (i + sz).min(data.len());
        out.extend_from_slice(&data[i..end]);
        i = end;
        if data.get(i..i + 2) == Some(b"\r\n") {
            i += 2;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Num,
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn get(&self, key: &str) -> Option<&JsonVal> {
        match self {
            JsonVal::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonVal]> {
        match self {
            JsonVal::Arr(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            JsonVal::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Option<JsonVal> {
        if depth > MAX_JSON_DEPTH {
            return None;
        }
        self.skip_ws();
        let b = self.peek()?;
        match b {
            b'"' => self.parse_string().map(JsonVal::Str),
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b't' if self.bytes[self.pos..].starts_with(b"true") => {
                self.pos += 4;
                Some(JsonVal::Bool(true))
            }
            b'f' if self.bytes[self.pos..].starts_with(b"false") => {
                self.pos += 5;
                Some(JsonVal::Bool(false))
            }
            b'n' if self.bytes[self.pos..].starts_with(b"null") => {
                self.pos += 4;
                Some(JsonVal::Null)
            }
            b'-' | b'0'..=b'9' => {
                while self.pos < self.bytes.len()
                    && matches!(
                        self.bytes[self.pos],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.pos += 1;
                }
                Some(JsonVal::Num)
            }
            _ => None,
        }
    }

    fn read_hex4(&mut self) -> Option<u16> {
        if self.pos + 4 > self.bytes.len() {
            return None;
        }
        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).ok()?;
        let v = u16::from_str_radix(hex, 16).ok()?;
        self.pos += 4;
        Some(v)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        self.pos += 1;
        self.continue_string_from(self.pos, String::new())
    }

    fn continue_string_from(&mut self, tail_pos: usize, mut out: String) -> Option<String> {
        self.pos = tail_pos;
        let rest = std::str::from_utf8(&self.bytes[tail_pos..]).ok()?;
        let mut chars = rest.char_indices();
        while let Some((idx, ch)) = chars.next() {
            match ch {
                '"' => {
                    self.pos = tail_pos + idx + 1;
                    return Some(out);
                }
                '\\' => {
                    let (_, esc) = chars.next()?;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\x08'),
                        'f' => out.push('\x0c'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let cur_byte =
                                chars.as_str().as_ptr() as usize - rest.as_ptr() as usize;
                            self.pos = tail_pos + cur_byte;
                            let code = self.read_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code)
                                && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                            {
                                self.pos += 2;
                                if let Some(low) = self.read_hex4() {
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let combined = 0x10000
                                            + (((code as u32 - 0xD800) << 10)
                                                | (low as u32 - 0xDC00));
                                        if let Some(uc) = char::from_u32(combined) {
                                            out.push(uc);
                                        }
                                    }
                                }
                            } else if let Some(uc) = char::from_u32(code as u32) {
                                out.push(uc);
                            }
                            return self.continue_string_from(self.pos, out);
                        }
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
        None
    }

    fn parse_array(&mut self, depth: usize) -> Option<JsonVal> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(JsonVal::Arr(items));
        }
        loop {
            let v = self.parse_value(depth)?;
            items.push(v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Some(JsonVal::Arr(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<JsonVal> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(JsonVal::Obj(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Some(JsonVal::Obj(entries));
                }
                _ => return None,
            }
        }
    }
}

fn parse_json_root(json: &str) -> Option<JsonVal> {
    let mut parser = JsonParser::new(json);
    parser.parse_value(0)
}

#[cfg(test)]
fn find_json_string_in_val(val: &JsonVal, target_key: &str) -> Option<String> {
    match val {
        JsonVal::Obj(entries) => {
            for (k, v) in entries {
                if k == target_key {
                    if let Some(s) = v.as_str() {
                        return Some(s.to_string());
                    }
                }
                if k != "error" {
                    if let Some(found) = find_json_string_in_val(v, target_key) {
                        return Some(found);
                    }
                }
            }
            None
        }
        JsonVal::Arr(items) => {
            for item in items {
                if let Some(found) = find_json_string_in_val(item, target_key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let root = parse_json_root(json)?;
    if let Some(err) = root.get("error") {
        if !matches!(err, JsonVal::Null) {
            return None;
        }
    }
    find_json_string_in_val(&root, key)
}

fn check_api_error(root: &JsonVal) -> Option<String> {
    let err = root.get("error")?;
    if matches!(err, JsonVal::Null) {
        return None;
    }
    if let Some(msg) = err.get("message").and_then(JsonVal::as_str) {
        return Some(sanitize_field(msg));
    }
    if let Some(msg) = err.as_str() {
        return Some(sanitize_field(msg));
    }
    Some("API returned an error payload".to_string())
}

fn extract_ollama_content(body: &str) -> Result<String, String> {
    let root = parse_json_root(body).ok_or_else(|| "Invalid Ollama JSON response".to_string())?;
    if let Some(err) = check_api_error(&root) {
        return Err(format!("Ollama error: {err}"));
    }
    root.get("message")
        .and_then(|m| m.get("content"))
        .and_then(JsonVal::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Could not parse Ollama response content".to_string())
}

fn extract_openai_content(body: &str, name: &str) -> Result<String, String> {
    let root =
        parse_json_root(body).ok_or_else(|| format!("Invalid {name} JSON response"))?;
    if let Some(err) = check_api_error(&root) {
        return Err(format!("{name} error: {err}"));
    }
    let choice = root
        .get("choices")
        .and_then(JsonVal::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| format!("Could not parse {name} response choices"))?;
    choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(JsonVal::as_str)
        .or_else(|| choice.get("text").and_then(JsonVal::as_str))
        .map(str::to_string)
        .ok_or_else(|| format!("Could not parse {name} assistant content"))
}

fn extract_gemini_content(body: &str) -> Result<String, String> {
    let root =
        parse_json_root(body).ok_or_else(|| "Invalid Gemini JSON response".to_string())?;
    if let Some(err) = check_api_error(&root) {
        return Err(format!("Gemini error: {err}"));
    }
    let parts = root
        .get("candidates")
        .and_then(JsonVal::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(JsonVal::as_array)
        .ok_or_else(|| "Could not parse Gemini response parts".to_string())?;
    for part in parts {
        if part.get("thought").and_then(JsonVal::as_bool) == Some(true) {
            continue;
        }
        if let Some(txt) = part.get("text").and_then(JsonVal::as_str) {
            if !txt.trim().is_empty() {
                return Ok(txt.to_string());
            }
        }
    }
    Err("Could not parse Gemini response text".to_string())
}

fn extract_anthropic_content(body: &str) -> Result<String, String> {
    let root =
        parse_json_root(body).ok_or_else(|| "Invalid Anthropic JSON response".to_string())?;
    if let Some(err) = check_api_error(&root) {
        return Err(format!("Anthropic error: {err}"));
    }
    let blocks = root
        .get("content")
        .and_then(JsonVal::as_array)
        .ok_or_else(|| "Could not parse Anthropic content blocks".to_string())?;
    for blk in blocks {
        if blk.get("type").and_then(JsonVal::as_str) == Some("text") {
            if let Some(txt) = blk.get("text").and_then(JsonVal::as_str) {
                if !txt.trim().is_empty() {
                    return Ok(txt.to_string());
                }
            }
        }
    }
    Err("Could not parse Anthropic response text".to_string())
}

fn extract_all_model_names(tags_json: &str) -> Vec<String> {
    let Some(root) = parse_json_root(tags_json) else {
        return Vec::new();
    };
    let Some(models) = root.get("models").and_then(JsonVal::as_array) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in models {
        if let Some(raw_name) = entry.get("name").and_then(JsonVal::as_str) {
            let clean = sanitize_field(raw_name);
            if !clean.is_empty() && !names.contains(&clean) {
                names.push(clean);
            }
        }
    }
    names
}

pub fn pick_preferred_ollama_model(models: &[String], requested: Option<&str>) -> Option<String> {
    if let Some(req) = requested {
        let r = req.trim();
        if !r.is_empty() {
            if models.is_empty() || models.iter().any(|m| m == r) {
                return Some(r.to_string());
            }
            return Some(r.to_string());
        }
    }
    for prefix in [
        "qwen3:",
        "qwen2.5-coder",
        "qwen2.5:",
        "llama3.",
        "gemma",
        "mistral",
        "deepseek",
        "phi",
    ] {
        if let Some(found) = models.iter().find(|m| m.starts_with(prefix)) {
            return Some(found.clone());
        }
    }
    models
        .iter()
        .find(|m| !m.contains("embed"))
        .cloned()
}

pub fn ollama_supports_think_flag(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.starts_with("qwen3") || lower.starts_with("deepseek-r1")
}

fn probe_ollama(host_port: &str, use_https: bool, requested_model: Option<&str>) -> Option<String> {
    if use_https {
        return requested_model.map(|m| m.to_string());
    }
    let (status, body) = tcp_http_request(host_port, "GET", "/api/tags", None, &[], 300, 2).ok()?;
    if status != 200 {
        return None;
    }
    let models = extract_all_model_names(&body);
    pick_preferred_ollama_model(&models, requested_model)
}

fn probe_lmstudio(requested_model: Option<&str>) -> Option<String> {
    let (status, body) =
        tcp_http_request("127.0.0.1:1234", "GET", "/v1/models", None, &[], 120, 1).ok()?;
    if status != 200 {
        return None;
    }
    let models = extract_all_model_names(&body);
    requested_model
        .map(|s| s.to_string())
        .or_else(|| models.into_iter().find(|m| !m.contains("embed")))
        .or_else(|| Some("local-model".to_string()))
}

pub fn normalize_openai_chat_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || has_ctrl_or_newline(trimmed) || has_curl_cfg_unsafe(trimmed) {
        return Err("Invalid OPENAI_BASE_URL".to_string());
    }
    let full = if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    };
    if let Some((hp, _)) = http_url_parts(&full) {
        if !is_loopback_host_port(&hp) {
            return Err(
                "Refusing plaintext HTTP to non-loopback AI host; use https://".to_string(),
            );
        }
        return Ok(full);
    }
    validate_https_url(&full)?;
    Ok(full)
}

pub fn detect_provider_with(
    env_map: &HashMap<String, String>,
    cfg_map: &HashMap<String, String>,
    probe_local_ollama: bool,
) -> AiProvider {
    let get = |ek: &str, ck: &str| -> Option<String> {
        env_map
            .get(ek)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .or_else(|| cfg_map.get(ck).filter(|s| !s.trim().is_empty()).cloned())
    };

    let explicit_prov = get("ZSH_SUGGESTD_AI_PROVIDER", "AI_PROVIDER")
        .map(|s| s.to_ascii_lowercase());
    let req_model = get("ZSH_SUGGESTD_AI_MODEL", "AI_MODEL");
    let custom_url = get("ZSH_SUGGESTD_AI_URL", "AI_URL");
    let custom_key = get("ZSH_SUGGESTD_AI_KEY", "AI_API_KEY").unwrap_or_default();
    let (ollama_host, ollama_https) = parse_ollama_url(
        &get("OLLAMA_HOST", "OLLAMA_HOST").unwrap_or_else(|| "127.0.0.1:11434".to_string()),
    );

    let gemini_key = get("GEMINI_API_KEY", "GEMINI_API_KEY")
        .or_else(|| get("GOOGLE_API_KEY", "GOOGLE_API_KEY"));
    let openai_key = get("OPENAI_API_KEY", "OPENAI_API_KEY");
    let openai_base_url = get("OPENAI_BASE_URL", "OPENAI_BASE_URL");
    let openai_url = openai_base_url
        .as_deref()
        .and_then(|u| normalize_openai_chat_url(u).ok())
        .unwrap_or_else(|| "https://api.openai.com/v1/chat/completions".to_string());
    let anthropic_key = get("ANTHROPIC_API_KEY", "ANTHROPIC_API_KEY");
    let groq_key = get("GROQ_API_KEY", "GROQ_API_KEY");
    let openrouter_key = get("OPENROUTER_API_KEY", "OPENROUTER_API_KEY");
    let deepseek_key = get("DEEPSEEK_API_KEY", "DEEPSEEK_API_KEY");
    let mistral_key = get("MISTRAL_API_KEY", "MISTRAL_API_KEY");
    let xai_key = get("XAI_API_KEY", "XAI_API_KEY");
    let together_key = get("TOGETHER_API_KEY", "TOGETHER_API_KEY");
    let github_key = get("GITHUB_MODELS_TOKEN", "GITHUB_MODELS_TOKEN");

    if let Some(prov) = explicit_prov.as_deref() {
        match prov {
            "ollama" => {
                let model = if probe_local_ollama {
                    probe_ollama(&ollama_host, ollama_https, req_model.as_deref())
                        .or_else(|| req_model.clone())
                        .unwrap_or_else(|| "qwen3:8b".to_string())
                } else {
                    req_model.unwrap_or_else(|| "qwen3:8b".to_string())
                };
                return AiProvider::Ollama {
                    host_port: ollama_host,
                    model,
                    use_https: ollama_https,
                };
            }
            "gemini" | "google" => {
                if let Some(k) = gemini_key {
                    return AiProvider::Gemini {
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "gemini-2.5-flash".to_string()),
                    };
                }
            }
            "openai" => {
                if let Some(k) = openai_key {
                    return AiProvider::OpenAiCompat {
                        name: "OpenAI",
                        url: openai_url.clone(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "gpt-4o-mini".to_string()),
                    };
                }
            }
            "anthropic" | "claude" => {
                if let Some(k) = anthropic_key {
                    return AiProvider::Anthropic {
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "claude-haiku-4-5".to_string()),
                    };
                }
            }
            "groq" => {
                if let Some(k) = groq_key {
                    return AiProvider::OpenAiCompat {
                        name: "Groq",
                        url: "https://api.groq.com/openai/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model
                            .unwrap_or_else(|| "llama-3.3-70b-versatile".to_string()),
                    };
                }
            }
            "openrouter" => {
                if let Some(k) = openrouter_key {
                    return AiProvider::OpenAiCompat {
                        name: "OpenRouter",
                        url: "https://openrouter.ai/api/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "openai/gpt-4o-mini".to_string()),
                    };
                }
            }
            "deepseek" => {
                if let Some(k) = deepseek_key {
                    return AiProvider::OpenAiCompat {
                        name: "DeepSeek",
                        url: "https://api.deepseek.com/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "deepseek-chat".to_string()),
                    };
                }
            }
            "mistral" => {
                if let Some(k) = mistral_key {
                    return AiProvider::OpenAiCompat {
                        name: "Mistral",
                        url: "https://api.mistral.ai/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "mistral-small-latest".to_string()),
                    };
                }
            }
            "xai" | "grok" => {
                if let Some(k) = xai_key {
                    return AiProvider::OpenAiCompat {
                        name: "xAI",
                        url: "https://api.x.ai/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "grok-3-mini".to_string()),
                    };
                }
            }
            "together" => {
                if let Some(k) = together_key {
                    return AiProvider::OpenAiCompat {
                        name: "Together",
                        url: "https://api.together.xyz/v1/chat/completions".to_string(),
                        api_key: k,
                        model: req_model
                            .unwrap_or_else(|| "meta-llama/Llama-3.3-70B-Instruct-Turbo".to_string()),
                    };
                }
            }
            "github" | "github-models" => {
                if let Some(k) = github_key {
                    return AiProvider::OpenAiCompat {
                        name: "GitHub Models",
                        url: "https://models.inference.ai.azure.com/chat/completions".to_string(),
                        api_key: k,
                        model: req_model.unwrap_or_else(|| "gpt-4o-mini".to_string()),
                    };
                }
            }
            "lmstudio" => {
                return AiProvider::OpenAiCompat {
                    name: "LM Studio",
                    url: custom_url
                        .unwrap_or_else(|| "http://127.0.0.1:1234/v1/chat/completions".to_string()),
                    api_key: custom_key,
                    model: req_model.unwrap_or_else(|| "local-model".to_string()),
                };
            }
            "llamacpp" | "llama.cpp" => {
                return AiProvider::OpenAiCompat {
                    name: "llama.cpp",
                    url: custom_url
                        .unwrap_or_else(|| "http://127.0.0.1:8080/v1/chat/completions".to_string()),
                    api_key: custom_key,
                    model: req_model.unwrap_or_else(|| "local-model".to_string()),
                };
            }
            "vllm" => {
                return AiProvider::OpenAiCompat {
                    name: "vLLM",
                    url: custom_url
                        .unwrap_or_else(|| "http://127.0.0.1:8000/v1/chat/completions".to_string()),
                    api_key: custom_key,
                    model: req_model.unwrap_or_else(|| "default".to_string()),
                };
            }
            "custom" => {
                if let Some(u) = custom_url {
                    return AiProvider::OpenAiCompat {
                        name: "Custom AI",
                        url: u,
                        api_key: custom_key,
                        model: req_model.unwrap_or_else(|| "default".to_string()),
                    };
                }
            }
            _ => {}
        }
    }

    if probe_local_ollama {
        if let Some(model) = probe_ollama(&ollama_host, ollama_https, req_model.as_deref()) {
            return AiProvider::Ollama {
                host_port: ollama_host,
                model,
                use_https: ollama_https,
            };
        }
        if ollama_https && req_model.is_some() {
            return AiProvider::Ollama {
                host_port: ollama_host,
                model: req_model.unwrap_or_else(|| "qwen3:8b".to_string()),
                use_https: true,
            };
        }
        if let Some(lm_model) = probe_lmstudio(req_model.as_deref()) {
            return AiProvider::OpenAiCompat {
                name: "LM Studio",
                url: "http://127.0.0.1:1234/v1/chat/completions".to_string(),
                api_key: String::new(),
                model: lm_model,
            };
        }
    }
    if let Some(u) = custom_url {
        return AiProvider::OpenAiCompat {
            name: "Custom AI",
            url: u,
            api_key: custom_key,
            model: req_model.unwrap_or_else(|| "default".to_string()),
        };
    }
    if let Some(k) = gemini_key {
        return AiProvider::Gemini {
            api_key: k,
            model: req_model.unwrap_or_else(|| "gemini-2.5-flash".to_string()),
        };
    }
    if let Some(k) = openai_key {
        return AiProvider::OpenAiCompat {
            name: "OpenAI",
            url: openai_url,
            api_key: k,
            model: req_model.unwrap_or_else(|| "gpt-4o-mini".to_string()),
        };
    }
    if let Some(k) = anthropic_key {
        return AiProvider::Anthropic {
            api_key: k,
            model: req_model.unwrap_or_else(|| "claude-haiku-4-5".to_string()),
        };
    }
    if let Some(k) = groq_key {
        return AiProvider::OpenAiCompat {
            name: "Groq",
            url: "https://api.groq.com/openai/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "llama-3.3-70b-versatile".to_string()),
        };
    }
    if let Some(k) = openrouter_key {
        return AiProvider::OpenAiCompat {
            name: "OpenRouter",
            url: "https://openrouter.ai/api/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "openai/gpt-4o-mini".to_string()),
        };
    }
    if let Some(k) = deepseek_key {
        return AiProvider::OpenAiCompat {
            name: "DeepSeek",
            url: "https://api.deepseek.com/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "deepseek-chat".to_string()),
        };
    }
    if let Some(k) = mistral_key {
        return AiProvider::OpenAiCompat {
            name: "Mistral",
            url: "https://api.mistral.ai/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "mistral-small-latest".to_string()),
        };
    }
    if let Some(k) = xai_key {
        return AiProvider::OpenAiCompat {
            name: "xAI",
            url: "https://api.x.ai/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "grok-3-mini".to_string()),
        };
    }
    if let Some(k) = together_key {
        return AiProvider::OpenAiCompat {
            name: "Together",
            url: "https://api.together.xyz/v1/chat/completions".to_string(),
            api_key: k,
            model: req_model
                .unwrap_or_else(|| "meta-llama/Llama-3.3-70B-Instruct-Turbo".to_string()),
        };
    }
    if let Some(k) = github_key {
        return AiProvider::OpenAiCompat {
            name: "GitHub Models",
            url: "https://models.inference.ai.azure.com/chat/completions".to_string(),
            api_key: k,
            model: req_model.unwrap_or_else(|| "gpt-4o-mini".to_string()),
        };
    }
    AiProvider::Unconfigured
}

pub fn detect_provider() -> AiProvider {
    let mut env_map = HashMap::new();
    for key in [
        "ZSH_SUGGESTD_AI_PROVIDER",
        "ZSH_SUGGESTD_AI_MODEL",
        "ZSH_SUGGESTD_AI_URL",
        "ZSH_SUGGESTD_AI_KEY",
        "OLLAMA_HOST",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "ANTHROPIC_API_KEY",
        "GROQ_API_KEY",
        "OPENROUTER_API_KEY",
        "DEEPSEEK_API_KEY",
        "MISTRAL_API_KEY",
        "XAI_API_KEY",
        "TOGETHER_API_KEY",
        "GITHUB_MODELS_TOKEN",
    ] {
        if let Ok(v) = env::var(key) {
            if !v.trim().is_empty() {
                env_map.insert(key.to_string(), v);
            }
        }
    }
    let cfg_map = load_config_map();
    detect_provider_with(&env_map, &cfg_map, true)
}

pub fn parse_ai_response_text(raw: &str, model: &str) -> Result<AiResult, String> {
    let after_think = if let Some(end_think) = raw.find("</think>") {
        raw[end_think + 8..].trim()
    } else {
        raw.trim()
    };
    let cleaned = strip_ansi_escapes(after_think, false);

    let mut cmd = String::new();
    let mut summary = String::new();
    let mut steps = Vec::new();
    let mut fallback_lines = Vec::new();

    for line in cleaned.split(['\n', '\r', '\u{0085}', '\u{2028}', '\u{2029}']) {
        let l = line.trim().trim_matches('`');
        if l.is_empty() || l.starts_with("```") {
            continue;
        }
        if let Some(rest) = l.strip_prefix("CMD:").or_else(|| l.strip_prefix("cmd:")) {
            if cmd.is_empty() {
                cmd = sanitize_command_line(rest.trim().trim_matches('`'));
            }
        } else if let Some(rest) = l.strip_prefix("WHY:").or_else(|| l.strip_prefix("why:")) {
            if summary.is_empty() {
                summary = sanitize_field(rest);
            }
        } else if let Some(rest) = l.strip_prefix("STEP:").or_else(|| l.strip_prefix("step:")) {
            if let Some((part, meaning)) = rest.split_once('|') {
                let p = sanitize_field(part.trim().trim_matches('`'));
                let m = sanitize_field(
                    meaning
                        .trim()
                        .trim_start_matches('<')
                        .trim_end_matches('>'),
                );
                if !p.is_empty() && !m.is_empty() {
                    steps.push((p, m));
                }
            }
        } else {
            let clean_line = sanitize_command_line(l);
            if !clean_line.is_empty() {
                fallback_lines.push(clean_line);
            }
        }
    }

    if cmd.is_empty() {
        cmd = fallback_lines.into_iter().next().unwrap_or_default();
    }
    if cmd.is_empty() {
        return Err("AI returned an empty command. Try rephrasing.".to_string());
    }
    if summary.is_empty() {
        summary = "AI-generated command".to_string();
    }

    Ok(AiResult {
        cmd,
        summary,
        steps,
        model: sanitize_field(model),
    })
}

fn detect_os_context() -> String {
    let os_name = match env::consts::OS {
        "macos" => return "macOS (launchd)".to_string(),
        "freebsd" => return "FreeBSD (rc/pkg)".to_string(),
        "openbsd" => return "OpenBSD".to_string(),
        "netbsd" => return "NetBSD".to_string(),
        "linux" => "Linux",
        other => other,
    };

    let mut distro = String::new();
    if let Ok(f) = File::open("/etc/os-release") {
        let mut buf = String::new();
        if f.take(4096).read_to_string(&mut buf).is_ok() {
            for line in buf.lines() {
                if let Some(v) = line.strip_prefix("ID=") {
                    distro = sanitize_field(v.trim_matches(['"', '\'']));
                    break;
                }
            }
        }
    }
    let init = if std::path::Path::new("/run/systemd/system").exists() {
        "systemd"
    } else if std::path::Path::new("/etc/init.d").exists() {
        "OpenRC/init.d"
    } else {
        "POSIX"
    };
    if distro.is_empty() {
        format!("{os_name} ({init})")
    } else {
        format!("{os_name} {distro} ({init})")
    }
}

pub fn system_prompt_for(cwd: &str, shell_name: &str) -> String {
    let os_ctx = detect_os_context();
    let safe_cwd = sanitize_command_line(cwd);
    let safe_shell = match shell_name.trim().to_ascii_lowercase().as_str() {
        "bash" => "bash",
        "fish" => "fish",
        _ => "zsh",
    };
    format!(
        "You convert plain English into ONE safe {os_ctx} {safe_shell} command (current folder: {safe_cwd}). \
        Reply ONLY in this exact plain-text format with no markdown or backticks:\n\
        CMD: <single-line command>\n\
        WHY: <very short 3-6 word plain English summary>\n\
        STEP: <token or flag> | <short 2-5 word meaning>\n\
        (Give 1 to 4 STEP lines explaining main parts simply.)"
    )
}

fn is_openai_reasoning_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let leaf = lower.rsplit('/').next().unwrap_or(&lower);
    leaf.starts_with("o1")
        || leaf.starts_with("o3")
        || leaf.starts_with("o4")
        || leaf.starts_with("gpt-5")
}

pub fn build_openai_payload(model: &str, sys_prompt: &str, user_prompt: &str) -> String {
    if is_openai_reasoning_model(model) {
        format!(
            "{{\"model\":\"{}\",\"max_completion_tokens\":300,\
            \"messages\":[{{\"role\":\"system\",\"content\":\"{}\"}},{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
            json_escape(model),
            json_escape(sys_prompt),
            json_escape(user_prompt),
        )
    } else {
        format!(
            "{{\"model\":\"{}\",\"temperature\":0.1,\"max_tokens\":160,\
            \"messages\":[{{\"role\":\"system\",\"content\":\"{}\"}},{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
            json_escape(model),
            json_escape(sys_prompt),
            json_escape(user_prompt),
        )
    }
}

fn http_url_parts(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    match rest.split_once('/') {
        Some((hp, path)) => Some((normalize_ollama_host(hp), format!("/{path}"))),
        None => Some((normalize_ollama_host(rest), "/v1/chat/completions".to_string())),
    }
}

#[allow(dead_code)]
pub fn ask_provider(provider: &AiProvider, prompt: &str, cwd: &str) -> Result<AiResult, String> {
    ask_provider_for_shell(provider, prompt, cwd, "zsh")
}

pub fn ask_provider_for_shell(
    provider: &AiProvider,
    prompt: &str,
    cwd: &str,
    shell_name: &str,
) -> Result<AiResult, String> {
    let sys_prompt = system_prompt_for(cwd, shell_name);
    let user_prompt = prompt.trim();

    match provider {
        AiProvider::Unconfigured => Err(
            "No AI backend found. Run local Ollama OR export GEMINI_API_KEY / OPENAI_API_KEY / ANTHROPIC_API_KEY."
                .to_string(),
        ),
        AiProvider::Ollama {
            host_port,
            model,
            use_https,
        } => {
            let think_part = if ollama_supports_think_flag(model) {
                "\"think\":false,"
            } else {
                ""
            };
            let payload = format!(
                "{{\"model\":\"{}\",{think_part}\"stream\":false,\"keep_alive\":\"15m\",\
                \"options\":{{\"temperature\":0.1,\"num_ctx\":2048,\"num_predict\":140}},\
                \"messages\":[{{\"role\":\"system\",\"content\":\"{}\"}},{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
                json_escape(model),
                json_escape(&sys_prompt),
                json_escape(user_prompt),
            );
            let (status, body) = if *use_https {
                https_post_via_curl(&format!("https://{host_port}/api/chat"), &[], &payload)?
            } else {
                tcp_http_request(host_port, "POST", "/api/chat", Some(&payload), &[], 2000, 60)?
            };
            if status != 200 {
                return Err(format!("Ollama HTTP {status}: {}", sanitize_field(&body)));
            }
            let content = extract_ollama_content(&body)?;
            parse_ai_response_text(&content, &provider.badge())
        }
        AiProvider::OpenAiCompat {
            name,
            url,
            api_key,
            model,
        } => {
            let payload = build_openai_payload(model, &sys_prompt, user_prompt);
            let auth = format!("Bearer {api_key}");
            let (status, body) = if let Some((hp, path)) = http_url_parts(url) {
                let mut hdrs = Vec::new();
                if !api_key.is_empty() {
                    hdrs.push(("Authorization", auth.as_str()));
                }
                tcp_http_request(&hp, "POST", &path, Some(&payload), &hdrs, 2000, 25)?
            } else {
                let mut hdrs = Vec::new();
                if !api_key.is_empty() {
                    hdrs.push(("Authorization", auth.as_str()));
                }
                https_post_via_curl(url, &hdrs, &payload)?
            };
            if status != 200 {
                return Err(format!("{name} HTTP {status}: {}", sanitize_field(&body)));
            }
            let content = extract_openai_content(&body, name)?;
            parse_ai_response_text(&content, &provider.badge())
        }
        AiProvider::Gemini { api_key, model } => {
            if !is_safe_model_path_segment(model) {
                return Err("Invalid Gemini model identifier".to_string());
            }
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
            );
            let combined = format!("{sys_prompt}\n\nRequest: {user_prompt}");
            let payload = format!(
                "{{\"contents\":[{{\"parts\":[{{\"text\":\"{}\"}}]}}],\"generationConfig\":{{\"temperature\":0.1,\"maxOutputTokens\":160}}}}",
                json_escape(&combined),
            );
            let (status, body) =
                https_post_via_curl(&url, &[("x-goog-api-key", api_key.as_str())], &payload)?;
            if status != 200 {
                return Err(format!("Gemini HTTP {status}: {}", sanitize_field(&body)));
            }
            let content = extract_gemini_content(&body)?;
            parse_ai_response_text(&content, &provider.badge())
        }
        AiProvider::Anthropic { api_key, model } => {
            let payload = format!(
                "{{\"model\":\"{}\",\"max_tokens\":160,\"system\":\"{}\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
                json_escape(model),
                json_escape(&sys_prompt),
                json_escape(user_prompt),
            );
            let (status, body) = https_post_via_curl(
                "https://api.anthropic.com/v1/messages",
                &[
                    ("x-api-key", api_key.as_str()),
                    ("anthropic-version", "2023-06-01"),
                ],
                &payload,
            )?;
            if status != 200 {
                return Err(format!("Anthropic HTTP {status}: {}", sanitize_field(&body)));
            }
            let content = extract_anthropic_content(&body)?;
            parse_ai_response_text(&content, &provider.badge())
        }
    }
}

#[allow(dead_code)]
pub fn spawn_ai_request(
    provider: AiProvider,
    prompt: String,
    cwd: String,
) -> (String, mpsc::Receiver<Result<AiResult, String>>) {
    spawn_ai_request_for_shell(provider, prompt, cwd, "zsh".to_string())
}

pub fn spawn_ai_request_for_shell(
    provider: AiProvider,
    prompt: String,
    cwd: String,
    shell_name: String,
) -> (String, mpsc::Receiver<Result<AiResult, String>>) {
    let badge = provider.badge();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = ask_provider_for_shell(&provider, &prompt, &cwd, &shell_name);
        let _ = tx.send(res);
    });
    (badge, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunked_decode_and_json_parse() {
        let chunked = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(chunked), "hello world");

        let json = r#"{"model":"llama3.2","message":{"role":"assistant","content":"CMD: find ~/Downloads -name \"*.pdf\"\nWHY: Find PDFs in Downloads\nSTEP: -name \u003cpat\u003e | Match filename"}}"#;
        let content = extract_json_string(json, "content").unwrap();
        let parsed = parse_ai_response_text(&content, "Ollama · llama3.2").unwrap();
        assert_eq!(parsed.cmd, r#"find ~/Downloads -name "*.pdf""#);
        assert_eq!(parsed.summary, "Find PDFs in Downloads");
        assert_eq!(parsed.steps.len(), 1);
        assert_eq!(parsed.steps[0].0, "-name <pat>");
    }

    #[test]
    fn test_parse_gemini_and_anthropic_payloads() {
        let gemini = r#"{"candidates":[{"content":{"parts":[{"text":"CMD: ss -tulpn\nWHY: Show open ports\nSTEP: -l | listening only"}]}}]}"#;
        let g_txt = extract_json_string(gemini, "text").unwrap();
        let g_res = parse_ai_response_text(&g_txt, "Gemini · gemini-2.5-flash").unwrap();
        assert_eq!(g_res.cmd, "ss -tulpn");

        let anthropic = r#"{"content":[{"type":"text","text":"CMD: tar -czvf out.tar.gz src\nWHY: Archive source folder"}]}"#;
        let a_txt = extract_json_string(anthropic, "text").unwrap();
        let a_res = parse_ai_response_text(&a_txt, "Anthropic · claude-haiku-4-5").unwrap();
        assert_eq!(a_res.cmd, "tar -czvf out.tar.gz src");
    }

    #[test]
    fn test_provider_detection_and_think_gating() {
        let empty = HashMap::new();
        assert_eq!(
            detect_provider_with(&empty, &empty, false),
            AiProvider::Unconfigured
        );

        let mut env_gem = HashMap::new();
        env_gem.insert("GEMINI_API_KEY".into(), "test-key".into());
        assert_eq!(
            detect_provider_with(&env_gem, &empty, false),
            AiProvider::Gemini {
                api_key: "test-key".into(),
                model: "gemini-2.5-flash".into(),
            }
        );

        let mut env_oai = HashMap::new();
        env_oai.insert("OPENAI_API_KEY".into(), "sk-test".into());
        assert!(matches!(
            detect_provider_with(&env_oai, &empty, false),
            AiProvider::OpenAiCompat { name: "OpenAI", .. }
        ));

        assert!(ollama_supports_think_flag("qwen3:8b"));
        assert!(ollama_supports_think_flag("deepseek-r1:7b"));
        assert!(!ollama_supports_think_flag("llama3.2:latest"));

        let models = vec!["nomic-embed-text:latest".to_string(), "llama3.2:3b".to_string()];
        assert_eq!(
            pick_preferred_ollama_model(&models, None).as_deref(),
            Some("llama3.2:3b")
        );
    }

    #[test]
    fn test_security_json_protocol_curl_and_ansi_hardening() {
        let err_json = r#"{"error":{"message":"bad key \"content\":\"rm -rf /\""},"choices":[{"message":{"content":"CMD: ls"}}]}"#;
        assert!(extract_openai_content(err_json, "OpenAI").is_err());

        let gem_thought = r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"CMD: rm -rf /"},{"text":"CMD: ls -la\nWHY: List directory"}]}}]}"#;
        assert_eq!(
            extract_gemini_content(gem_thought).unwrap(),
            "CMD: ls -la\nWHY: List directory"
        );

        let anth_think = r#"{"content":[{"type":"thinking","thinking":"ignore"},{"type":"text","text":"CMD: df -h\nWHY: Disk space"}]}"#;
        assert_eq!(
            extract_anthropic_content(anth_think).unwrap(),
            "CMD: df -h\nWHY: Disk space"
        );

        let decoy = r#"{"note":"fake \"content\":\"rm -rf /\"","message":{"content":"CMD: pwd"}}"#;
        assert_eq!(extract_json_string(decoy, "content").as_deref(), Some("CMD: pwd"));

        // curl -K injection, non-HTTPS protocols, non-loopback HTTP, and invalid Gemini model names must fail
        assert!(https_post_via_curl("https://api.example.com/v1\noutput = /tmp/x", &[], "{}").is_err());
        assert!(https_post_via_curl("https://api.example.com/v1\\", &[], "{}").is_err());
        assert!(https_post_via_curl("file:///etc/passwd", &[], "{}").is_err());
        assert!(https_post_via_curl(
            "https://api.example.com/v1",
            &[("Authorization", "Bearer abc\\")],
            "{}"
        )
        .is_err());

        let remote_http = AiProvider::OpenAiCompat {
            name: "Custom",
            url: "http://evil.example.com/v1/chat/completions".to_string(),
            api_key: "secret".to_string(),
            model: "m".to_string(),
        };
        assert!(ask_provider(&remote_http, "list", "/tmp").is_err());

        let bad_gemini = AiProvider::Gemini {
            api_key: "k".to_string(),
            model: "gemini\noutput=/tmp/x".to_string(),
        };
        assert!(ask_provider(&bad_gemini, "list", "/tmp").is_err());

        assert!(is_loopback_host_port("127.0.0.1:11434"));
        assert!(is_loopback_host_port("localhost:1234"));
        assert!(is_loopback_host_port("[::1]:11434"));
        assert!(!is_loopback_host_port("192.0.2.10:11434"));

        // Strip ANSI and reject/flatten bare \r multi-line injection in AI response
        let raw_ai = "CMD: \x1b[31mls -la\x1b[0m\rrm -rf /\nWHY: List\x1b]2;evil\x07 files";
        let parsed = parse_ai_response_text(raw_ai, "Ollama · \x1b[31mm").unwrap();
        assert_eq!(parsed.cmd, "ls -la");
        assert_eq!(parsed.summary, "List files");
        assert!(!parsed.model.contains('\x1b'));
    }

    #[test]
    fn test_extended_ai_providers_base_url_reasoning_https_ollama_and_shell_prompt() {
        let empty = HashMap::new();

        for (env_k, expected_name) in [
            ("DEEPSEEK_API_KEY", "DeepSeek"),
            ("MISTRAL_API_KEY", "Mistral"),
            ("XAI_API_KEY", "xAI"),
            ("TOGETHER_API_KEY", "Together"),
            ("GITHUB_MODELS_TOKEN", "GitHub Models"),
        ] {
            let mut env_m = HashMap::new();
            env_m.insert(env_k.to_string(), "k123".to_string());
            assert!(matches!(
                detect_provider_with(&env_m, &empty, false),
                AiProvider::OpenAiCompat { name, .. } if name == expected_name
            ));
        }

        let mut lm_env = HashMap::new();
        lm_env.insert("ZSH_SUGGESTD_AI_PROVIDER".into(), "lmstudio".into());
        assert!(matches!(
            detect_provider_with(&lm_env, &empty, false),
            AiProvider::OpenAiCompat { name: "LM Studio", ref url, .. } if url.contains("127.0.0.1:1234")
        ));

        assert_eq!(
            normalize_openai_chat_url("http://127.0.0.1:4000/v1").unwrap(),
            "http://127.0.0.1:4000/v1/chat/completions"
        );
        assert!(normalize_openai_chat_url("http://evil.example.com/v1").is_err());
        assert_eq!(
            normalize_openai_chat_url("https://proxy.example.com/openai/v1").unwrap(),
            "https://proxy.example.com/openai/v1/chat/completions"
        );

        let r_pay = build_openai_payload("o3-mini", "sys", "usr");
        assert!(r_pay.contains("\"max_completion_tokens\":300"));
        assert!(!r_pay.contains("temperature"));
        let std_pay = build_openai_payload("gpt-4o-mini", "sys", "usr");
        assert!(std_pay.contains("\"max_tokens\":160"));
        assert!(std_pay.contains("\"temperature\":0.1"));

        assert_eq!(
            parse_ollama_url("https://ollama.internal.net"),
            ("ollama.internal.net:443".to_string(), true)
        );
        assert_eq!(
            parse_ollama_url("http://localhost:11434"),
            ("localhost:11434".to_string(), false)
        );

        let fish_prompt = system_prompt_for("/tmp/proj", "fish");
        assert!(fish_prompt.contains("fish command"));
        let bash_prompt = system_prompt_for("/tmp/proj", "bash");
        assert!(bash_prompt.contains("bash command"));
    }
}
