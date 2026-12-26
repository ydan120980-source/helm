//! On-demand, strictly loopback-only (`127.0.0.1:0`) per-slot local preview proxy bridge
//! for the Phase 2 Experience Compare Studio.
//!
//! Security & SPA compatibility guarantees:
//! - Never starts on app boot; binds lazily only when the user opens a local compare session.
//! - Runs TWO dedicated loopback listeners (`before` slot + `after` slot) on `127.0.0.1:0` with
//!   CSPRNG 128-bit session tokens (`uuid::Uuid::new_v4()`), so modern SPA dev servers (Vite /
//!   Next.js / CRA / Webpack) using root-relative assets (`/src/main.tsx`, `/@vite/client`,
//!   `/_next/static/...`) resolve 100% natively without 403 path-prefix mismatches.
//! - Strict DNS Rebinding guard (`Host` MUST match `127.0.0.1:<slot_port>`), bounded request/header
//!   reads, CRLF/control-char rejection, self-proxy port guard, active connection cap (`<= 32`),
//!   and OOM-safe bounded chunked transfer decoding (never allocates unbounded discard buffers).
//! - Dual-stack `localhost` fallback (`127.0.0.1` -> `[::1]`), bracketed IPv6 `Host` header,
//!   proper `HEAD` forwarding, upstream `Location` rewriting, and untouched passthrough for
//!   compressed (`gzip`/`br`/`deflate`) responses.

use helm_agent_mesh::{validate_local_preview_url, BackendPerfMetrics, PerfHotspot};
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_PROXY_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_REQUEST_LINE_BYTES: usize = 8 * 1024;
const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
const MAX_REQUEST_HEADERS: usize = 64;
const MAX_RESPONSE_HEADERS: usize = 128;
const MAX_CHUNK_LINE_BYTES: usize = 1024;
const MAX_CONCURRENT_CONNS: usize = 32;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(6);

static ACTIVE_CONNS: AtomicUsize = AtomicUsize::new(0);
static BRIDGE_GEN: AtomicU64 = AtomicU64::new(1);

struct ConnGuard;
impl Drop for ConnGuard {
    fn drop(&mut self) {
        ACTIVE_CONNS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_conn() -> Option<ConnGuard> {
    let mut cur = ACTIVE_CONNS.load(Ordering::Acquire);
    loop {
        if cur >= MAX_CONCURRENT_CONNS {
            return None;
        }
        match ACTIVE_CONNS.compare_exchange_weak(
            cur,
            cur + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Some(ConnGuard),
            Err(next) => cur = next,
        }
    }
}

struct SlotServer {
    port: u16,
    token: String,
    target: Arc<Mutex<Option<ParsedLoopbackTarget>>>,
}

struct BridgeServerState {
    before: SlotServer,
    after: SlotServer,
}

static BRIDGE_STATE: OnceLock<Result<BridgeServerState, String>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedCompareBridge {
    pub origin: String,
    pub before_origin: String,
    pub after_origin: String,
    pub before_iframe_url: String,
    pub after_iframe_url: String,
    pub before_mode: String,
    pub after_mode: String,
}

fn generate_session_token() -> String {
    Uuid::new_v4().simple().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedLoopbackTarget {
    host: String,
    port: u16,
    base_path: String,
    is_https: bool,
}

impl ParsedLoopbackTarget {
    fn host_header(&self) -> String {
        if self.host == "::1" {
            format!("[::1]:{}", self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    fn origin_string(&self) -> String {
        let scheme = if self.is_https { "https" } else { "http" };
        format!("{scheme}://{}", self.host_header())
    }
}

fn parse_loopback_target(url: &str) -> Result<ParsedLoopbackTarget, String> {
    let valid = validate_local_preview_url(url)?;
    // Strip client-side #fragment so it is never sent on the HTTP request line
    let without_frag = valid.split('#').next().unwrap_or(&valid);
    let is_https = without_frag.to_ascii_lowercase().starts_with("https://");
    let rest = if is_https {
        &without_frag[8..]
    } else {
        &without_frag[7..]
    };
    let split_idx = rest.find(['/', '?']);
    let (authority, raw_path) = match split_idx {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let mut base_path = if raw_path.starts_with('?') {
        format!("/{raw_path}")
    } else if raw_path.is_empty() {
        "/".to_owned()
    } else {
        raw_path.to_owned()
    };
    // Collapse multiple leading slashes so `/enter` can never emit protocol-relative `Location: //evil.com`
    while base_path.starts_with("//") {
        base_path.remove(0);
    }

    let (host, port) = if let Some(v6_rest) = authority.strip_prefix("[::1]") {
        let port = if let Some(p) = v6_rest.strip_prefix(':') {
            p.parse::<u16>().map_err(|_| "INVALID_PORT".to_owned())?
        } else if is_https {
            443
        } else {
            80
        };
        ("::1".to_owned(), port)
    } else if let Some((h, p)) = authority.split_once(':') {
        let port = p.parse::<u16>().map_err(|_| "INVALID_PORT".to_owned())?;
        (h.to_ascii_lowercase(), port)
    } else {
        (authority.to_ascii_lowercase(), if is_https { 443 } else { 80 })
    };
    if port == 0 {
        return Err("INVALID_PORT".to_owned());
    }
    if host != "127.0.0.1" && host != "localhost" && host != "::1" {
        return Err("PREVIEW_URL_NON_LOOPBACK_REJECTED".to_owned());
    }
    Ok(ParsedLoopbackTarget {
        host,
        port,
        base_path,
        is_https,
    })
}

fn spawn_slot_server(slot: &'static str) -> Result<SlotServer, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("PREVIEW_BRIDGE_BIND_FAILED:{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("PREVIEW_BRIDGE_ADDR_FAILED:{e}"))?
        .port();
    let token = generate_session_token();
    let target = Arc::new(Mutex::new(None));
    let target_clone = Arc::clone(&target);
    let tok_clone = token.clone();
    std::thread::Builder::new()
        .name(format!("helm-preview-{slot}"))
        .spawn(move || {
            for incoming in listener.incoming().flatten() {
                let Some(guard) = try_acquire_conn() else {
                    let mut s = incoming;
                    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
                    let _ = write_http_response(
                        &mut s,
                        "503 Service Unavailable",
                        "text/plain",
                        b"Too many concurrent preview connections",
                        &[],
                        false,
                    );
                    continue;
                };
                let target_ref = Arc::clone(&target_clone);
                let tok_ref = tok_clone.clone();
                let spawn_res = std::thread::Builder::new()
                    .name(format!("helm-preview-{slot}-conn"))
                    .spawn(move || {
                        let _guard = guard;
                        let _ = handle_client(incoming, slot, port, &tok_ref, &target_ref);
                    });
                if spawn_res.is_err() {
                    // guard already moved or dropped
                }
            }
        })
        .map_err(|e| format!("PREVIEW_BRIDGE_THREAD_FAILED:{e}"))?;

    Ok(SlotServer {
        port,
        token,
        target,
    })
}

fn ensure_bridge_started() -> Result<&'static BridgeServerState, String> {
    let res = BRIDGE_STATE.get_or_init(|| {
        let before = spawn_slot_server("before")?;
        let after = spawn_slot_server("after")?;
        Ok(BridgeServerState { before, after })
    });
    res.as_ref().map_err(Clone::clone)
}

pub fn prepare_compare_bridge(
    before_url: Option<&str>,
    after_url: Option<&str>,
) -> Result<PreparedCompareBridge, String> {
    let parsed_before = match before_url.map(str::trim) {
        Some("") | None => None,
        Some(u) => Some(parse_loopback_target(u)?),
    };
    let parsed_after = match after_url.map(str::trim) {
        Some("") | None => None,
        Some(u) => Some(parse_loopback_target(u)?),
    };

    let state = ensure_bridge_started()?;
    let own_ports = [state.before.port, state.after.port];
    if let Some(ref b) = parsed_before {
        if own_ports.contains(&b.port) {
            return Err("PREVIEW_URL_SELF_PROXY_REJECTED".to_owned());
        }
    }
    if let Some(ref a) = parsed_after {
        if own_ports.contains(&a.port) {
            return Err("PREVIEW_URL_SELF_PROXY_REJECTED".to_owned());
        }
    }

    if let Ok(mut guard) = state.before.target.lock() {
        *guard = parsed_before.as_ref().filter(|t| !t.is_https).cloned();
    }
    if let Ok(mut guard) = state.after.target.lock() {
        *guard = parsed_after.as_ref().filter(|t| !t.is_https).cloned();
    }

    let before_slot_origin = format!("http://127.0.0.1:{}", state.before.port);
    let after_slot_origin = format!("http://127.0.0.1:{}", state.after.port);
    let gen = BRIDGE_GEN.fetch_add(1, Ordering::Relaxed);

    let (before_origin, before_iframe_url, before_mode) = match parsed_before.as_ref() {
        Some(t) if !t.is_https => (
            before_slot_origin.clone(),
            format!("{before_slot_origin}/__helm/{}/enter?r={gen}", state.before.token),
            "proxy".to_owned(),
        ),
        Some(t) => (
            t.origin_string(),
            format!("{}{}", t.origin_string(), t.base_path),
            "direct_https".to_owned(),
        ),
        None => (
            before_slot_origin.clone(),
            format!("{before_slot_origin}/__helm/{}/sandbox?r={gen}", state.before.token),
            "sandbox".to_owned(),
        ),
    };

    let (after_origin, after_iframe_url, after_mode) = match parsed_after.as_ref() {
        Some(t) if !t.is_https => (
            after_slot_origin.clone(),
            format!("{after_slot_origin}/__helm/{}/enter?r={gen}", state.after.token),
            "proxy".to_owned(),
        ),
        Some(t) => (
            t.origin_string(),
            format!("{}{}", t.origin_string(), t.base_path),
            "direct_https".to_owned(),
        ),
        None => (
            after_slot_origin.clone(),
            format!("{after_slot_origin}/__helm/{}/sandbox?r={gen}", state.after.token),
            "sandbox".to_owned(),
        ),
    };

    Ok(PreparedCompareBridge {
        origin: before_origin.clone(),
        before_origin,
        after_origin,
        before_iframe_url,
        after_iframe_url,
        before_mode,
        after_mode,
    })
}

fn read_line_bounded<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Option<String>, String> {
    let mut buf = Vec::new();
    let mut total = 0usize;
    loop {
        let avail = reader
            .fill_buf()
            .map_err(|e| format!("READ_ERROR:{e}"))?;
        if avail.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total + take > max_bytes {
                return Err("LINE_TOO_LONG".to_owned());
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            break;
        } else {
            let take = avail.len();
            if total + take > max_bytes {
                return Err("LINE_TOO_LONG".to_owned());
            }
            buf.extend_from_slice(avail);
            total += take;
            reader.consume(take);
        }
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn has_header_ctl(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, String)],
    head_only: bool,
) -> std::io::Result<()> {
    let mut header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        if !has_header_ctl(k) && !has_header_ctl(v) {
            header.push_str(k);
            header.push_str(": ");
            header.push_str(v);
            header.push_str("\r\n");
        }
    }
    header.push_str("\r\n");
    stream.write_all(header.as_bytes())?;
    if !head_only && !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

fn is_valid_slot_host(host_header: Option<&str>, expected_port: u16) -> bool {
    let Some(h) = host_header.map(str::trim) else {
        return false;
    };
    let expected = format!("127.0.0.1:{expected_port}");
    h.eq_ignore_ascii_case(&expected)
}

fn handle_client(
    mut client: TcpStream,
    slot: &'static str,
    my_port: u16,
    expected_token: &str,
    target_lock: &Arc<Mutex<Option<ParsedLoopbackTarget>>>,
) -> std::io::Result<()> {
    let _ = client.set_read_timeout(Some(IO_TIMEOUT));
    let _ = client.set_write_timeout(Some(IO_TIMEOUT));

    let mut reader = BufReader::new(client.try_clone()?);
    let Ok(Some(request_line)) = read_line_bounded(&mut reader, MAX_REQUEST_LINE_BYTES) else {
        return Ok(());
    };
    let trimmed_req = request_line.trim_end_matches(['\r', '\n']);
    if has_header_ctl(trimmed_req) {
        return write_http_response(&mut client, "400 Bad Request", "text/plain", b"Invalid characters", &[], false);
    }
    let parts: Vec<&str> = trimmed_req.split_whitespace().collect();
    if parts.len() < 2 {
        return write_http_response(&mut client, "400 Bad Request", "text/plain", b"Bad Request", &[], false);
    }
    let method = parts[0];
    let req_target = parts[1];
    let head_only = method == "HEAD";
    if method != "GET" && method != "HEAD" {
        return write_http_response(
            &mut client,
            "405 Method Not Allowed",
            "text/plain",
            b"Only GET/HEAD allowed in preview bridge",
            &[],
            false,
        );
    }
    if !req_target.starts_with('/') || has_header_ctl(req_target) {
        return write_http_response(&mut client, "400 Bad Request", "text/plain", b"Invalid target", &[], false);
    }

    let mut accept_header = String::from("*/*");
    let mut host_header: Option<String> = None;
    let mut header_count = 0usize;
    loop {
        let Ok(Some(line)) = read_line_bounded(&mut reader, MAX_HEADER_LINE_BYTES) else {
            return write_http_response(&mut client, "400 Bad Request", "text/plain", b"Malformed headers", &[], head_only);
        };
        let stripped = line.trim_end_matches(['\r', '\n']);
        if stripped.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_REQUEST_HEADERS || has_header_ctl(stripped) {
            return write_http_response(&mut client, "400 Bad Request", "text/plain", b"Header limit/syntax error", &[], head_only);
        }
        if let Some((k, v)) = stripped.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("accept") {
                accept_header = val.to_owned();
            } else if key.eq_ignore_ascii_case("host") {
                host_header = Some(val.to_owned());
            }
        }
    }

    // Strict DNS Rebinding protection: Host header MUST match this slot's exact loopback address
    if !is_valid_slot_host(host_header.as_deref(), my_port) {
        return write_http_response(&mut client, "403 Forbidden", "text/plain", b"Forbidden Host", &[], head_only);
    }

    let helm_prefix = format!("/__helm/{expected_token}/");
    if let Some(subpath) = req_target.strip_prefix(&helm_prefix) {
        let (clean_sub, query_str) = subpath.split_once('?').unwrap_or((subpath, ""));
        let is_dark = query_str.split('&').any(|kv| kv == "theme=dark");
        if clean_sub == "inspector.js" {
            return write_http_response(
                &mut client,
                "200 OK",
                "application/javascript; charset=utf-8",
                INSPECTOR_CLIENT_JS.as_bytes(),
                &[],
                head_only,
            );
        }
        if clean_sub == "sandbox" {
            let html = render_sandbox_html(slot, expected_token, is_dark);
            return write_http_response(
                &mut client,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
                &[],
                head_only,
            );
        }
        if clean_sub == "enter" {
            let target = target_lock.lock().ok().and_then(|g| g.clone());
            let Some(t) = target else {
                return write_http_response(&mut client, "404 Not Found", "text/plain", b"No local preview target", &[], head_only);
            };
            return write_http_response(
                &mut client,
                "302 Found",
                "text/plain",
                b"Redirecting to local preview",
                &[("Location", t.base_path)],
                head_only,
            );
        }
        return write_http_response(&mut client, "404 Not Found", "text/plain", b"Not Found", &[], head_only);
    }

    // Reject any attempt to touch foreign /__helm/... token paths
    if req_target.starts_with("/__helm/") {
        return write_http_response(&mut client, "403 Forbidden", "text/plain", b"Invalid preview token", &[], head_only);
    }

    // Proxy all root-relative and nested SPA paths ONLY when an explicit loopback target is active
    let target = target_lock.lock().ok().and_then(|g| g.clone());
    let Some(target) = target else {
        return write_http_response(&mut client, "403 Forbidden", "text/plain", b"Preview proxy inactive", &[], head_only);
    };

    proxy_local_http(&mut client, &target, method, req_target, &accept_header, expected_token, slot)
}

fn connect_loopback(host: &str, port: u16) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = match host {
        "127.0.0.1" => vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)],
        "::1" => vec![SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port)],
        // Windows Vite 5+ / Node 18+ may bind either IPv4 127.0.0.1 or IPv6 [::1] for "localhost"
        "localhost" => vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
        ],
        _ => return Err("NON_LOOPBACK_CONNECT_REFUSED".to_owned()),
    };
    let mut last_err = String::from("CONNECT_FAILED");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

fn rewrite_redirect_location(raw: &str, target: &ParsedLoopbackTarget) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_header_ctl(trimmed) {
        return None;
    }
    let candidates = [
        target.origin_string(),
        format!("http://127.0.0.1:{}", target.port),
        format!("http://localhost:{}", target.port),
        format!("http://[::1]:{}", target.port),
    ];
    for prefix in &candidates {
        if let Some(rest) = trimmed.strip_prefix(prefix.as_str()) {
            let mut safe = if rest.is_empty() { "/".to_owned() } else { rest.to_owned() };
            while safe.starts_with("//") {
                safe.remove(0);
            }
            return Some(safe);
        }
    }
    // Never forward protocol-relative (`//evil.com`) or external-origin (`https://evil.com`) redirects
    if trimmed.starts_with("//") || trimmed.contains("://") {
        return None;
    }
    Some(trimmed.to_owned())
}

fn proxy_local_http(
    client: &mut TcpStream,
    target: &ParsedLoopbackTarget,
    method: &str,
    upstream_path: &str,
    accept_header: &str,
    token: &str,
    slot: &str,
) -> std::io::Result<()> {
    let head_only = method == "HEAD";
    let Ok(mut upstream) = connect_loopback(&target.host, target.port) else {
        let msg = format!(
            "无法连接本地开发服 {}:{}，请确认开发服务器已启动。",
            target.host, target.port
        );
        return write_http_response(client, "502 Bad Gateway", "text/plain; charset=utf-8", msg.as_bytes(), &[], head_only);
    };
    let _ = upstream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = upstream.set_write_timeout(Some(IO_TIMEOUT));

    let req = format!(
        "{method} {upstream_path} HTTP/1.1\r\nHost: {}\r\nAccept: {accept_header}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        target.host_header()
    );
    if upstream.write_all(req.as_bytes()).is_err() || upstream.flush().is_err() {
        return write_http_response(client, "502 Bad Gateway", "text/plain", b"Upstream write failed", &[], head_only);
    }

    let mut up_reader = BufReader::new(upstream);
    let Ok(Some(status_line)) = read_line_bounded(&mut up_reader, MAX_HEADER_LINE_BYTES) else {
        return write_http_response(client, "502 Bad Gateway", "text/plain", b"Empty upstream response", &[], head_only);
    };
    let status_trimmed = status_line.trim_end_matches(['\r', '\n']);
    let status_rest = status_trimmed
        .split_once(' ')
        .map(|(_, s)| s.trim())
        .filter(|s| !s.is_empty() && !has_header_ctl(s))
        .unwrap_or("200 OK");

    let mut content_type = "application/octet-stream".to_owned();
    let mut content_encoding: Option<String> = None;
    let mut location_header: Option<String> = None;
    let mut is_chunked = false;
    let mut up_hdrs = 0usize;
    loop {
        let Ok(Some(line)) = read_line_bounded(&mut up_reader, MAX_HEADER_LINE_BYTES) else {
            break;
        };
        let stripped = line.trim_end_matches(['\r', '\n']);
        if stripped.is_empty() {
            break;
        }
        up_hdrs += 1;
        if up_hdrs > MAX_RESPONSE_HEADERS {
            break;
        }
        if let Some((k, v)) = stripped.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("content-type") && !has_header_ctl(val) {
                content_type = val.to_owned();
            } else if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if key.eq_ignore_ascii_case("content-encoding") && !has_header_ctl(val) {
                let enc = val.to_ascii_lowercase();
                if !enc.is_empty() && enc != "identity" {
                    content_encoding = Some(val.to_owned());
                }
            } else if key.eq_ignore_ascii_case("location") && !has_header_ctl(val) {
                location_header = rewrite_redirect_location(val, target);
            }
        }
    }

    let mut extra_headers: Vec<(&str, String)> = Vec::new();
    if let Some(loc) = location_header {
        extra_headers.push(("Location", loc));
    }
    if let Some(ref enc) = content_encoding {
        extra_headers.push(("Content-Encoding", enc.clone()));
    }

    if head_only {
        return write_http_response(client, status_rest, &content_type, &[], &extra_headers, true);
    }

    let mut body = Vec::new();
    if is_chunked {
        body = read_chunked_body(&mut up_reader, MAX_PROXY_RESPONSE_BYTES);
    } else {
        let mut limited = up_reader.take(MAX_PROXY_RESPONSE_BYTES as u64);
        let _ = limited.read_to_end(&mut body);
    }

    let is_html = content_type.to_ascii_lowercase().contains("text/html");
    if is_html && content_encoding.is_none() {
        let html = String::from_utf8_lossy(&body).into_owned();
        let injected = inject_inspector_into_html(&html, token, slot);
        return write_http_response(
            client,
            status_rest,
            &content_type,
            injected.as_bytes(),
            &extra_headers,
            false,
        );
    }

    write_http_response(client, status_rest, &content_type, &body, &extra_headers, false)
}

fn inject_inspector_into_html(html: &str, token: &str, slot: &str) -> String {
    let tag = format!(
        r#"<script src="/__helm/{token}/inspector.js" data-helm-slot="{slot}"></script>"#
    );
    let lower = html.to_ascii_lowercase();
    // Insert right after `<head...>` so our inspector loads before app scripts
    if let Some(head_start) = lower.find("<head") {
        if let Some(rel_end) = lower[head_start..].find('>') {
            let insert_at = head_start + rel_end + 1;
            if html.is_char_boundary(insert_at) {
                let mut out = String::with_capacity(html.len() + tag.len() + 2);
                out.push_str(&html[..insert_at]);
                out.push_str(&tag);
                out.push_str(&html[insert_at..]);
                return out;
            }
        }
    }
    if let Some(pos) = lower.find("</body>") {
        if html.is_char_boundary(pos) {
            let mut out = String::with_capacity(html.len() + tag.len() + 2);
            out.push_str(&html[..pos]);
            out.push_str(&tag);
            out.push_str(&html[pos..]);
            return out;
        }
    }
    format!("{html}{tag}")
}

fn percentile_sorted(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted.get(idx.min(sorted.len() - 1)).copied()
}

/// Runs a strictly loopback-only HTTP latency & reliability probe (`1 warmup + N measured GETs`).
/// Never connects to remote hosts, caps body reads to 1 MB per request and total wall time to 15s.
pub fn probe_loopback_http_perf(
    url: &str,
    runs: u32,
) -> Result<(BackendPerfMetrics, Vec<PerfHotspot>), String> {
    let target = parse_loopback_target(url)?;
    if target.is_https {
        return Err("PERF_PROBE_HTTP_LOOPBACK_ONLY".to_owned());
    }
    if let Some(Ok(state)) = BRIDGE_STATE.get() {
        if target.port == state.before.port || target.port == state.after.port {
            return Err("PREVIEW_URL_SELF_PROXY_REJECTED".to_owned());
        }
    }
    let sample_runs = runs.clamp(3, 30);
    let wall_budget = Duration::from_secs(15);
    let req_bytes = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        target.base_path,
        target.host_header()
    );

    let single_req = |t: &ParsedLoopbackTarget| -> Result<(f64, u16, u64), String> {
        let t0 = Instant::now();
        let mut s = connect_loopback(&t.host, t.port)?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
        s.write_all(req_bytes.as_bytes())
            .map_err(|e| format!("WRITE_ERR:{e}"))?;
        let _ = s.flush();
        let mut reader = BufReader::new(s);
        let status_line = read_line_bounded(&mut reader, MAX_HEADER_LINE_BYTES)?
            .ok_or_else(|| "EMPTY_RESPONSE".to_owned())?;
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let mut hdrs = 0usize;
        loop {
            let Ok(Some(line)) = read_line_bounded(&mut reader, MAX_HEADER_LINE_BYTES) else {
                break;
            };
            if line.trim_end_matches(['\r', '\n']).is_empty() {
                break;
            }
            hdrs += 1;
            if hdrs > MAX_RESPONSE_HEADERS {
                break;
            }
        }
        let mut body_buf = Vec::new();
        reader
            .take(1024 * 1024)
            .read_to_end(&mut body_buf)
            .map_err(|e| format!("BODY_READ_ERR:{e}"))?;
        let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
        Ok((elapsed_ms, status_code, body_buf.len() as u64))
    };

    let batch_start = Instant::now();
    // 1 unmeasured warmup request so first-socket setup doesn't skew steady-state numbers
    let _ = single_req(&target);

    let measure_start = Instant::now();
    let mut latencies: Vec<f64> = Vec::with_capacity(sample_runs as usize);
    let mut attempted = 0u32;
    let mut http_responses = 0u32;
    let mut errors = 0u32;
    let mut last_bytes: Option<u64> = None;
    for _ in 0..sample_runs {
        if batch_start.elapsed() >= wall_budget {
            break;
        }
        attempted += 1;
        match single_req(&target) {
            Ok((ms, code, bytes)) => {
                http_responses += 1;
                last_bytes = Some(bytes);
                if code == 0 || code >= 500 {
                    errors += 1;
                } else {
                    latencies.push(ms);
                }
            }
            Err(_) => {
                errors += 1;
            }
        }
    }
    if attempted == 0 || (latencies.is_empty() && http_responses == 0) {
        return Err(format!(
            "PERF_PROBE_UNREACHABLE:{}:{}",
            target.host, target.port
        ));
    }
    latencies.sort_by(f64::total_cmp);
    let p50 = percentile_sorted(&latencies, 0.50);
    let p95 = percentile_sorted(&latencies, 0.95);
    let p99 = percentile_sorted(&latencies, 0.99);
    let max_ms = latencies.last().copied();
    let wall_secs = measure_start.elapsed().as_secs_f64().max(0.001);
    let rps = ((latencies.len() as f64 / wall_secs) * 10.0).round() / 10.0;
    let err_pct = ((errors as f64 / attempted as f64) * 1000.0).round() / 10.0;

    let mut hotspots = Vec::new();
    if let Some(p95_val) = p95 {
        if p95_val > 250.0 {
            hotspots.push(PerfHotspot {
                name: target.base_path.clone(),
                kind: "io_wait".to_owned(),
                location: Some(format!("{}{}", target.origin_string(), target.base_path)),
                count: Some(latencies.len() as u32),
                avg_ms: p50,
                max_ms,
                impact_summary: format!("本地接口实测 p95 耗时达 {p95_val:.1}ms（阈值 250ms），存在显著尾延迟"),
            });
        }
    }
    if errors > 0 {
        hotspots.push(PerfHotspot {
            name: format!("HTTP 失败响应 ({errors}/{attempted})"),
            kind: "http_errors".to_owned(),
            location: Some(format!("{}{}", target.origin_string(), target.base_path)),
            count: Some(errors),
            avg_ms: p50,
            max_ms,
            impact_summary: format!("压测期间出现 {errors} 次 5xx 或连接失败，错误率 {err_pct:.1}%"),
        });
    }

    Ok((
        BackendPerfMetrics {
            target_label: Some(format!("{}{}", target.host_header(), target.base_path)),
            sample_count: Some(attempted),
            p50_ms: p50,
            p95_ms: p95,
            p99_ms: p99,
            max_ms,
            error_rate_pct: Some(err_pct),
            throughput_rps: Some(rps),
            payload_bytes: last_bytes,
            db_query_count: None,
            n_plus_one_count: None,
            io_wait_ms: None,
        },
        hotspots,
    ))
}

fn read_chunked_body<R: BufRead>(reader: &mut R, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Ok(Some(size_line)) = read_line_bounded(reader, MAX_CHUNK_LINE_BYTES) else {
            break;
        };
        let hex_part = size_line
            .trim_end_matches(['\r', '\n'])
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        if chunk_len == 0 {
            break;
        }
        let remaining = max_bytes.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        let to_read = chunk_len.min(remaining);
        let start_len = out.len();
        out.resize(start_len + to_read, 0);
        if reader.read_exact(&mut out[start_len..]).is_err() {
            out.truncate(start_len);
            break;
        }
        // If this chunk already hits the byte cap, stop immediately without allocating any discard buffer
        if chunk_len > to_read {
            break;
        }
        // Consume trailing CRLF or bare LF safely
        let mut next_b = [0u8; 1];
        if reader.read_exact(&mut next_b).is_err() {
            break;
        }
        if next_b[0] == b'\r' {
            let mut lf = [0u8; 1];
            let _ = reader.read_exact(&mut lf);
        }
    }
    out
}

const INSPECTOR_CLIENT_JS: &str = r#"(() => {
  if (window.__helmCompareInspectorInstalled) return;
  window.__helmCompareInspectorInstalled = true;
  const scriptEl = document.currentScript;
  const slot = (scriptEl && scriptEl.getAttribute('data-helm-slot')) || 'after';
  let annotateMode = false;
  let syncScroll = true;
  let syncClick = true;
  let playbackRate = 1;
  let paused = false;
  let suppressScroll = false;
  let suppressClick = false;
  let animTickTimer = null;
  let lastPostedMs = null;
  let lastPostedCount = -1;
  let lastPostedPaused = null;

  const overlay = document.createElement('div');
  overlay.setAttribute('data-helm-inspector-ui', '1');
  overlay.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483646;border:1.5px solid #007aff;background:rgba(0,122,255,0.10);border-radius:6px;display:none;box-sizing:border-box;';
  const badge = document.createElement('div');
  badge.setAttribute('data-helm-inspector-ui', '1');
  badge.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;background:#111318;color:#fff;font:500 11px/1.35 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;padding:3px 7px;border-radius:6px;display:none;white-space:nowrap;box-shadow:0 4px 12px rgba(0,0,0,0.22);';

  const ensureOverlay = () => {
    if (!overlay.isConnected && document.body) document.body.appendChild(overlay);
    if (!badge.isConnected && document.body) document.body.appendChild(badge);
  };

  const cssSelectorOf = (el) => {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + CSS.escape(el.id);
    const parts = [];
    let cur = el;
    for (let d = 0; cur && cur.nodeType === 1 && d < 4; d++) {
      let seg = cur.tagName.toLowerCase();
      const tid = cur.getAttribute('data-testid') || cur.getAttribute('data-action');
      if (tid) { seg += `[data-testid="${tid}"]`; parts.unshift(seg); break; }
      if (typeof cur.className === 'string' && cur.className.trim()) {
        const cls = cur.className.trim().split(/\s+/).slice(0, 2).map(c => c.replace(/[^a-zA-Z0-9_-]/g, '')).filter(Boolean);
        if (cls.length) seg += '.' + cls.join('.');
      }
      parts.unshift(seg);
      cur = cur.parentElement;
    }
    return parts.join(' > ');
  };

  const reactStackOf = (el) => {
    const out = [];
    try {
      const key = Object.keys(el).find(k => k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$'));
      let fiber = key ? el[key] : null;
      let steps = 0;
      while (fiber && out.length < 5 && steps < 40) {
        steps++;
        const t = fiber.type;
        const name = typeof t === 'function' ? (t.displayName || t.name) : (t && typeof t === 'object' ? (t.displayName || (t.render && t.render.name)) : null);
        if (name && /^[A-Z]/.test(name) && !out.includes(name)) out.push(name);
        fiber = fiber.return;
      }
    } catch (_) {}
    if (!out.length) {
      let cur = el;
      while (cur && cur.nodeType === 1 && out.length < 5) {
        const tag = cur.getAttribute('data-component');
        if (tag && !out.includes(tag)) out.push(tag);
        cur = cur.parentElement;
      }
    }
    return out;
  };

  const keyframeAnimations = () => {
    const anims = document.getAnimations ? document.getAnimations() : [];
    return anims.filter((a) => !(typeof CSSTransition !== 'undefined' && a instanceof CSSTransition));
  };

  const applyAnimations = (forcePost = false) => {
    try {
      const anims = keyframeAnimations();
      let maxTime = 0;
      for (const a of anims) {
        try {
          a.playbackRate = playbackRate;
          if (paused) a.pause();
          else if (a.playState === 'paused') a.play();
          const t = Number(a.currentTime);
          if (Number.isFinite(t) && t > maxTime) maxTime = t;
        } catch (_) {}
      }
      const rounded = Math.round(maxTime);
      const changed = rounded !== lastPostedMs || anims.length !== lastPostedCount || paused !== lastPostedPaused;
      if (forcePost || (anims.length > 0 && changed) || (anims.length === 0 && lastPostedCount > 0)) {
        lastPostedMs = rounded;
        lastPostedCount = anims.length;
        lastPostedPaused = paused;
        window.parent.postMessage({
          type: 'helm:anim-time',
          slot,
          timestampMs: rounded,
          activeCount: anims.length,
          paused,
          playbackRate,
        }, '*');
      }
    } catch (_) {}
  };

  const stepAnimations = (deltaMs) => {
    paused = true;
    try {
      const anims = keyframeAnimations();
      let maxTime = 0;
      for (const a of anims) {
        try {
          a.pause();
          const cur = Number(a.currentTime) || 0;
          const next = Math.max(0, cur + deltaMs);
          a.currentTime = next;
          if (next > maxTime) maxTime = next;
        } catch (_) {}
      }
      const rounded = Math.round(maxTime);
      lastPostedMs = rounded;
      lastPostedCount = anims.length;
      lastPostedPaused = true;
      window.parent.postMessage({
        type: 'helm:anim-time',
        slot,
        timestampMs: rounded,
        activeCount: anims.length,
        paused: true,
        playbackRate,
      }, '*');
    } catch (_) {}
  };

  const runDomAudit = () => {
    const vw = window.innerWidth, vh = window.innerHeight;
    const docOverflowX = Math.max(0, Math.round(document.documentElement.scrollWidth - vw));
    let clipped = 0, layoutTransitions = 0, smallTargets = 0, brokenImages = 0;
    const samples = [];
    for (const el of document.querySelectorAll('*')) {
      if (el.getAttribute('data-helm-inspector-ui')) continue;
      const s = getComputedStyle(el);
      if (s.display === 'none' || s.visibility === 'hidden' || parseFloat(s.opacity) === 0) continue;
      const r = el.getBoundingClientRect();
      if (r.width <= 0.5 || r.height <= 0.5) continue;
      const hides = s.overflowX === 'hidden' || s.overflowX === 'clip' || s.overflowY === 'hidden' || s.overflowY === 'clip';
      if (hides && s.textOverflow !== 'ellipsis' && (el.scrollWidth - el.clientWidth > 3 || el.scrollHeight - el.clientHeight > 3)) {
        clipped++;
        if (samples.length < 6) samples.push('裁切: ' + cssSelectorOf(el));
      }
      const tp = s.transitionProperty || '';
      if (s.transitionDuration !== '0s' && /\b(all|width|height|top|left|right|bottom|margin|padding)\b/.test(tp)) {
        layoutTransitions++;
        if (samples.length < 6) samples.push('布局过渡(' + tp + '): ' + cssSelectorOf(el));
      }
      if (el.matches('button,a,[role="button"],input,select') && (r.width < 24 || r.height < 24)) {
        smallTargets++;
        if (samples.length < 6) samples.push('热区过小(' + Math.round(r.width) + 'x' + Math.round(r.height) + '): ' + cssSelectorOf(el));
      }
      if (el.tagName === 'IMG' && (!el.complete || el.naturalWidth === 0)) brokenImages++;
    }
    window.parent.postMessage({
      type: 'helm:dom-audit-result',
      slot,
      report: { viewport: vw + 'x' + vh, docOverflowX, clipped, layoutTransitions, smallTargets, brokenImages, samples },
    }, '*');
  };

  window.addEventListener('scroll', () => {
    if (!syncScroll || suppressScroll) return;
    const maxY = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
    const maxX = Math.max(1, document.documentElement.scrollWidth - window.innerWidth);
    window.parent.postMessage({
      type: 'helm:scroll',
      slot,
      ratioX: window.scrollX / maxX,
      ratioY: window.scrollY / maxY,
    }, '*');
  }, { passive: true });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && annotateMode) {
      e.preventDefault();
      window.parent.postMessage({ type: 'helm:annotate-cancel', slot }, '*');
    }
  }, true);

  document.addEventListener('mousemove', (e) => {
    if (!annotateMode) { overlay.style.display = 'none'; badge.style.display = 'none'; return; }
    ensureOverlay();
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el || el.getAttribute('data-helm-inspector-ui')) return;
    const r = el.getBoundingClientRect();
    overlay.style.display = 'block';
    overlay.style.left = r.left + 'px';
    overlay.style.top = r.top + 'px';
    overlay.style.width = r.width + 'px';
    overlay.style.height = r.height + 'px';
    const stack = reactStackOf(el);
    const tag = stack.length ? '<' + stack[0] + '>' : el.tagName.toLowerCase();
    badge.textContent = tag + ' · ' + Math.round(r.width) + '×' + Math.round(r.height);
    badge.style.display = 'block';
    badge.style.left = Math.max(6, Math.min(window.innerWidth - 180, r.left)) + 'px';
    badge.style.top = (r.top > 28 ? r.top - 24 : r.bottom + 6) + 'px';
  }, true);

  document.addEventListener('click', (e) => {
    const el = e.target instanceof Element ? e.target : null;
    if (!el || el.getAttribute('data-helm-inspector-ui')) return;
    if (annotateMode) {
      e.preventDefault();
      e.stopPropagation();
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      const anims = keyframeAnimations();
      const curMs = anims.reduce((acc, a) => Math.max(acc, Number(a.currentTime) || 0), 0);
      const hasTrans = s.transitionDuration && s.transitionDuration !== '0s' && s.transitionDuration !== '0ms';
      const motionMeta = hasTrans
        ? `transition ${s.transitionProperty}`
        : (s.animationName && s.animationName !== 'none' ? `animation ${s.animationName}` : 'no-transition');
      window.parent.postMessage({
        type: 'helm:annotate-pick',
        slot,
        selector: cssSelectorOf(el),
        componentStack: reactStackOf(el),
        textPreview: (el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 80),
        computedSummary: `${Math.round(r.width)}×${Math.round(r.height)} · font ${s.fontSize} · radius ${s.borderRadius} · ${motionMeta}`,
        animationTimestampMs: anims.length ? Math.round(curMs) : null,
        playbackRate,
      }, '*');
      return;
    }
    if (syncClick && !suppressClick) {
      window.parent.postMessage({
        type: 'helm:click',
        slot,
        selector: cssSelectorOf(el),
        rx: e.clientX / Math.max(1, window.innerWidth),
        ry: e.clientY / Math.max(1, window.innerHeight),
      }, '*');
    }
  }, true);

  window.addEventListener('message', (ev) => {
    if (ev.source !== window.parent) return;
    const msg = ev.data;
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'helm:set-options') {
      if (typeof msg.theme === 'string' && document.body && document.body.hasAttribute('data-helm-sandbox')) {
        document.body.classList.toggle('dark', msg.theme === 'dark');
      }
      if (typeof msg.reducedMotion === 'boolean' && document.body && document.body.hasAttribute('data-helm-sandbox')) {
        document.body.classList.toggle('helm-reduced-motion', msg.reducedMotion);
      }
      if (typeof msg.annotateMode === 'boolean') {
        annotateMode = msg.annotateMode;
        if (!annotateMode) { overlay.style.display = 'none'; badge.style.display = 'none'; }
      }
      if (typeof msg.syncScroll === 'boolean') syncScroll = msg.syncScroll;
      if (typeof msg.syncClick === 'boolean') syncClick = msg.syncClick;
      let animDirty = false;
      if (typeof msg.playbackRate === 'number' && msg.playbackRate !== playbackRate) { playbackRate = msg.playbackRate; animDirty = true; }
      if (typeof msg.paused === 'boolean' && msg.paused !== paused) { paused = msg.paused; animDirty = true; }
      if (animDirty) applyAnimations(true);
    } else if (msg.type === 'helm:step-anim') {
      stepAnimations(Number(msg.deltaMs) || 50);
    } else if (msg.type === 'helm:apply-scroll') {
      suppressScroll = true;
      const maxY = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
      const maxX = Math.max(1, document.documentElement.scrollWidth - window.innerWidth);
      window.scrollTo(Math.round((msg.ratioX || 0) * maxX), Math.round((msg.ratioY || 0) * maxY));
      setTimeout(() => { suppressScroll = false; }, 60);
    } else if (msg.type === 'helm:apply-click') {
      suppressClick = true;
      try {
        let target = msg.selector ? document.querySelector(msg.selector) : null;
        if (!target && typeof msg.rx === 'number' && typeof msg.ry === 'number') {
          target = document.elementFromPoint(msg.rx * window.innerWidth, msg.ry * window.innerHeight);
        }
        if (target && typeof target.click === 'function') target.click();
      } catch (_) {}
      setTimeout(() => { suppressClick = false; }, 80);
    } else if (msg.type === 'helm:run-dom-audit') {
      runDomAudit();
    } else if (msg.type === 'helm:run-perf-probe') {
      const start = performance.now();
      const deltas = [];
      let last = start;
      let longTaskCount = 0;
      let maxLongTaskMs = 0;
      let tbtMs = 0;
      let clsScore = 0;
      let clsSupported = false;
      let ltSupported = false;
      let domMutations = 0;
      const obsList = [];
      try {
        if (typeof PerformanceObserver !== 'undefined') {
          const ltObs = new PerformanceObserver((list) => {
            ltSupported = true;
            for (const e of list.getEntries()) {
              longTaskCount++;
              if (e.duration > maxLongTaskMs) maxLongTaskMs = e.duration;
              tbtMs += Math.max(0, e.duration - 50);
            }
          });
          ltObs.observe({ entryTypes: ['longtask'] });
          obsList.push(ltObs);
          ltSupported = true;
        }
      } catch (_) {}
      try {
        if (typeof PerformanceObserver !== 'undefined') {
          const clsObs = new PerformanceObserver((list) => {
            clsSupported = true;
            for (const e of list.getEntries()) {
              if (!e.hadRecentInput && typeof e.value === 'number') clsScore += e.value;
            }
          });
          clsObs.observe({ type: 'layout-shift', buffered: true });
          obsList.push(clsObs);
          clsSupported = true;
        }
      } catch (_) {}
      let mutObs = null;
      try {
        mutObs = new MutationObserver((records) => { domMutations += records.length; });
        if (document.body) mutObs.observe(document.body, { childList: true, subtree: true, attributes: true });
      } catch (_) {}
      const tick = (now) => {
        if (now > last) deltas.push(now - last);
        last = now;
        if (now - start < 900) {
          requestAnimationFrame(tick);
        } else {
          for (const o of obsList) { try { o.disconnect(); } catch (_) {} }
          if (mutObs) { try { mutObs.disconnect(); } catch (_) {} }
          const elapsedSec = Math.max(0.1, (now - start) / 1000);
          const avgDelta = deltas.length ? (deltas.reduce((a, b) => a + b, 0) / deltas.length) : null;
          const sortedD = deltas.slice().sort((a, b) => b - a);
          const p5Delta = sortedD.length ? sortedD[Math.min(sortedD.length - 1, Math.floor(sortedD.length * 0.05))] : null;
          const droppedFrames = deltas.filter((d) => d > 22).length;
          const mem = performance && performance.memory && typeof performance.memory.usedJSHeapSize === 'number'
            ? Math.round((performance.memory.usedJSHeapSize / (1024 * 1024)) * 100) / 100
            : null;
          window.parent.postMessage({
            type: 'helm:perf-probe-result',
            slot,
            metrics: {
              avgFps: avgDelta ? Math.round((1000 / avgDelta) * 10) / 10 : null,
              p5Fps: p5Delta ? Math.round((1000 / p5Delta) * 10) / 10 : null,
              droppedFrames,
              longTaskCount: ltSupported ? longTaskCount : null,
              maxLongTaskMs: ltSupported ? Math.round(maxLongTaskMs * 10) / 10 : null,
              totalBlockingTimeMs: ltSupported ? Math.round(tbtMs * 10) / 10 : null,
              clsScore: clsSupported ? Math.round(clsScore * 1000) / 1000 : null,
              domMutationsPerSec: Math.round((domMutations / elapsedSec) * 10) / 10,
              jsHeapMb: mem,
            },
          }, '*');
        }
      };
      requestAnimationFrame(tick);
    }
  });

  animTickTimer = setInterval(() => {
    if (!paused && document.visibilityState === 'visible') applyAnimations(false);
  }, 240);
  window.addEventListener('pagehide', () => clearInterval(animTickTimer));
})();"#;

fn render_sandbox_html(side: &str, token: &str, is_dark: bool) -> String {
    let is_after = side == "after";
    let label = if is_after { "改后精修版（Apple 质感 + 合成层动效）" } else { "改前旧版（含布局过渡与对比度瑕疵）" };
    let body_class = if is_dark { "dark" } else { "" };
    let card_style = if is_after {
        "border-radius:14px;border:1px solid var(--sb-border);transition:transform 260ms cubic-bezier(0.22,1,0.36,1),opacity 220ms ease;"
    } else {
        "border-radius:6px;border:2px solid var(--sb-before-border);transition:all 280ms linear;"
    };
    let pill_label = if is_after { "WCAG AA 5.53:1" } else { "对比度偏低 3.19:1" };
    let pill_style = if is_after {
        "background:var(--sb-ok-bg);color:var(--sb-ok-text);"
    } else {
        "background:var(--sb-bad-bg);color:var(--sb-bad-text);"
    };
    let pulse_anim = if is_after {
        "@keyframes helmFloat { 0%,100% { transform: translateY(0px) scale(1); opacity:0.94; } 50% { transform: translateY(-4px) scale(1.012); opacity:1; } }"
    } else {
        "@keyframes helmFloat { 0%,100% { transform: translateY(0px); opacity:0.72; } 50% { transform: translateY(-9px); opacity:1; } }"
    };
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8" /><title>Helm Experience Sandbox · {side}</title>
<style>
  :root {{ --sb-bg:#f6f6f8; --sb-card:#ffffff; --sb-text:#111318; --sb-muted:#5a5f6c; --sb-border:rgba(15,23,42,0.09); --sb-before-border:rgba(148,163,184,0.45); --sb-accent:#007aff; --sb-ok-bg:rgba(22,163,74,0.12); --sb-ok-text:#15803d; --sb-bad-bg:rgba(239,68,68,0.12); --sb-bad-text:#ef4444; }}
  body.dark {{ --sb-bg:#0c0c10; --sb-card:#15151b; --sb-text:#f3f3f6; --sb-muted:#9a9da8; --sb-border:rgba(255,255,255,0.10); --sb-before-border:rgba(148,163,184,0.34); --sb-accent:#5ea0ff; --sb-ok-bg:rgba(74,222,128,0.14); --sb-ok-text:#86efac; --sb-bad-bg:rgba(239,68,68,0.16); --sb-bad-text:#f87171; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; padding:14px 16px; font-family:Inter,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif; background:var(--sb-bg); color:var(--sb-text); line-height:1.45; }}
  .hero {{ background:var(--sb-card); padding:14px 16px; margin-bottom:10px; {card_style} }}
  .hero:hover {{ transform: translateY(-2px); }}
  .pill {{ display:inline-flex; align-items:center; gap:6px; padding:2px 9px; border-radius:999px; font-size:11px; font-weight:600; white-space:nowrap; font-variant-numeric:tabular-nums; {pill_style} }}
  .pulse {{ margin-top:10px; height:42px; border-radius:10px; background:linear-gradient(90deg,rgba(0,122,255,0.14),rgba(0,122,255,0.04)); display:flex; align-items:center; justify-content:space-between; padding:0 14px; animation: helmFloat 1.8s ease-in-out infinite; }}
  .btn {{ min-height:28px; padding:4px 12px; border-radius:8px; border:1px solid var(--sb-border); background:var(--sb-text); color:var(--sb-card); font-size:12px; cursor:pointer; }}
  .btn:focus-visible {{ outline:none; box-shadow:0 0 0 2px var(--sb-accent); }}
  .list {{ display:flex; flex-direction:column; gap:7px; }}
  .row {{ background:var(--sb-card); padding:10px 14px; display:flex; justify-content:space-between; align-items:center; {card_style} }}
  .num {{ font-variant-numeric: tabular-nums; font-weight:600; font-size:13px; }}
  {pulse_anim}
  body.helm-reduced-motion .pulse {{ animation:none; }}
  body.helm-reduced-motion .hero, body.helm-reduced-motion .row {{ transition:none; }}
  @media (prefers-reduced-motion: reduce) {{ .pulse {{ animation:none; }} .hero,.row {{ transition:none; }} }}
</style>
<script src="/__helm/{token}/inspector.js" data-helm-slot="{side}"></script>
</head><body class="{body_class}" data-helm-sandbox="1" data-side="{side}">
  <section class="hero" data-component="CompareHeroCard" data-testid="hero-card">
    <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
      <strong style="font-size:14px;">{label}</strong>
      <span class="pill" data-component="StatusPill">{pill_label}</span>
    </div>
    <p style="margin:6px 0 0;font-size:12px;color:var(--sb-muted);">开启上方「慢放 0.25x / 暂停定格」可逐帧检查动效曲线；开启「点选批注」后直接点击任意区块即可生成带选择器与组件栈的 Agent 修复单。</p>
    <div class="pulse" data-component="MotionPulseBar" data-testid="motion-bar">
      <span style="font-size:12px;font-weight:500;">WAAPI 动效曲线观察条（支持 0.25× 慢放与 ±50ms 定格）</span>
      <button class="btn" type="button" data-component="ActionButton" data-action="toggle-demo" onclick="this.textContent=this.textContent==='已触发'?'同步点击测试':'已触发'">同步点击测试</button>
    </div>
  </section>
  <div class="list" data-component="MetricsList">
    <div class="row" data-component="MetricRow"><span>主工作区首字响应</span><span class="num">142 ms</span></div>
    <div class="row" data-component="MetricRow"><span>上下文缓存命中率</span><span class="num">91.4%</span></div>
    <div class="row" data-component="MetricRow"><span>自定义工作面刷新频率</span><span class="num">60 s</span></div>
    <div class="row" data-component="MetricRow"><span>视觉红线拦截命中</span><span class="num">0 项</span></div>
    <div class="row" data-component="MetricRow"><span>滚动同步验证行 #5</span><span class="num">1,280 × 800</span></div>
    <div class="row" data-component="MetricRow"><span>滚动同步验证行 #6</span><span class="num">1,440 × 900</span></div>
    <div class="row" data-component="MetricRow"><span>滚动同步验证行 #7</span><span class="num">390 × 844</span></div>
  </div>
</body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_BRIDGE_LOCK: Mutex<()> = Mutex::new(());

    fn http_get(port: u16, host_hdr: &str, method: &str, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!("{method} {path} HTTP/1.1\r\nHost: {host_hdr}\r\nConnection: close\r\n\r\n");
        s.write_all(req.as_bytes()).unwrap();
        let _ = s.flush();
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    }

    #[test]
    fn parses_loopback_and_rejects_remote_targets() {
        let ok = parse_loopback_target("http://127.0.0.1:5173/app?tab=1#sec").unwrap();
        assert_eq!(ok.host, "127.0.0.1");
        assert_eq!(ok.port, 5173);
        assert_eq!(ok.base_path, "/app?tab=1");
        assert!(!ok.is_https);

        let q = parse_loopback_target("http://127.0.0.1:5173?tab=2").unwrap();
        assert_eq!(q.base_path, "/?tab=2");

        let v6 = parse_loopback_target("http://[::1]:4173").unwrap();
        assert_eq!(v6.host_header(), "[::1]:4173");

        // Leading double slashes collapse to single slash to prevent protocol-relative open redirects
        let dbl = parse_loopback_target("http://127.0.0.1:5173//evil.com/path").unwrap();
        assert_eq!(dbl.base_path, "/evil.com/path");
        assert!(rewrite_redirect_location("https://evil.com/phish", &dbl).is_none());
        assert!(rewrite_redirect_location("//evil.com/phish", &dbl).is_none());
        assert_eq!(
            rewrite_redirect_location("http://127.0.0.1:5173/ok", &dbl).as_deref(),
            Some("/ok")
        );

        assert!(parse_loopback_target("https://evil.example.com").is_err());
        assert!(parse_loopback_target("file:///C:/secret.txt").is_err());
        assert!(parse_loopback_target("http://localhost:0").is_err());
    }

    #[test]
    fn bridge_starts_lazily_and_serves_sandbox_with_token_guard() {
        let _lock = TEST_BRIDGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prepared = prepare_compare_bridge(None, None).unwrap();
        assert_eq!(prepared.before_mode, "sandbox");
        assert_eq!(prepared.after_mode, "sandbox");
        assert_ne!(prepared.before_origin, prepared.after_origin);
        assert!(prepared.before_iframe_url.starts_with(&prepared.before_origin));
        assert!(prepared.after_iframe_url.contains("/sandbox"));

        let state = ensure_bridge_started().unwrap();
        // Reject DNS rebinding Host header
        let bad_host = http_get(state.before.port, "evil.com:80", "GET", &format!("/__helm/{}/sandbox", state.before.token));
        assert!(bad_host.starts_with("HTTP/1.1 403"));
        // Reject self-proxy loop
        let self_url = format!("http://127.0.0.1:{}", state.before.port);
        assert!(prepare_compare_bridge(Some(&self_url), None).is_err());
    }

    #[test]
    fn proxy_handles_root_relative_assets_redirects_and_head() {
        let _lock = TEST_BRIDGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Spin up tiny local mock dev server
        let mock = TcpListener::bind("127.0.0.1:0").unwrap();
        let mock_port = mock.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in mock.incoming().flatten().take(4) {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first = req.lines().next().unwrap_or("");
                if first.starts_with("HEAD ") {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\n");
                } else if first.contains("/assets/app.js") {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nContent-Length: 14\r\nConnection: close\r\n\r\nconsole.log(1)");
                } else if first.contains("/redir") {
                    let resp = format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{mock_port}/target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let html = "<!doctype html><html><head><title>T</title></head><body>ok</body></html>";
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-Frame-Options: DENY\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
                    let _ = stream.write_all(resp.as_bytes());
                }
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });

        let target_url = format!("http://127.0.0.1:{mock_port}/");
        let prep = prepare_compare_bridge(Some(&target_url), None).unwrap();
        let prep2 = prepare_compare_bridge(Some(&target_url), None).unwrap();
        assert_eq!(prep.before_mode, "proxy");
        assert_ne!(prep.before_iframe_url, prep2.before_iframe_url);
        let state = ensure_bridge_started().unwrap();
        let host = format!("127.0.0.1:{}", state.before.port);

        // 0. /enter?r=... redirects cleanly with single-slash Location
        let enter_path = prep2
            .before_iframe_url
            .strip_prefix(&prep2.before_origin)
            .unwrap();
        let enter_resp = http_get(state.before.port, &host, "GET", enter_path);
        assert!(enter_resp.starts_with("HTTP/1.1 302"));
        assert!(enter_resp.contains("Location: /\r\n"));

        // 1. HTML injects inspector.js right after <head> and strips X-Frame-Options
        let html_resp = http_get(state.before.port, &host, "GET", "/");
        assert!(html_resp.starts_with("HTTP/1.1 200"));
        assert!(!html_resp.contains("X-Frame-Options"));
        assert!(html_resp.contains("<head><script src=\"/__helm/"));

        // 2. Root-relative SPA asset resolves cleanly with 200 OK (never 403!)
        let js_resp = http_get(state.before.port, &host, "GET", "/assets/app.js");
        assert!(js_resp.starts_with("HTTP/1.1 200"));
        assert!(js_resp.contains("console.log(1)"));

        // 3. 302 redirect rewrites upstream origin to relative path
        let redir_resp = http_get(state.before.port, &host, "GET", "/redir");
        assert!(redir_resp.starts_with("HTTP/1.1 302"));
        assert!(redir_resp.contains("Location: /target"));

        // 4. HEAD returns headers with empty body
        let head_resp = http_get(state.before.port, &host, "HEAD", "/");
        assert!(head_resp.starts_with("HTTP/1.1 200"));
        let body_part = head_resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        assert!(body_part.is_empty());

        // Reset bridge back to sandbox
        let _ = prepare_compare_bridge(None, None);
    }

    #[test]
    fn chunked_decoder_handles_extensions_lf_and_never_ooms_on_gigantic_chunk_size() {
        let valid = b"5 ;ext=1\nhello\n6\r\n world\r\n0\r\n\r\n";
        let mut cursor = BufReader::new(&valid[..]);
        assert_eq!(read_chunked_body(&mut cursor, 1024), b"hello world");

        // Gigantic chunk size header must cap cleanly to max_bytes without OOM allocating discard buffer
        let bomb = b"7fffffffffffffff\r\nabcdef";
        let mut cursor2 = BufReader::new(&bomb[..]);
        let decoded = read_chunked_body(&mut cursor2, 4);
        assert_eq!(decoded, b"abcd");
    }

    #[test]
    fn loopback_http_perf_probe_measures_real_p50_p95_and_rejects_remote() {
        assert!(probe_loopback_http_perf("https://example.com", 5).is_err());

        let mock = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = mock.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in mock.incoming().flatten().take(6) {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}");
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });
        let (metrics, hotspots) = probe_loopback_http_perf(&format!("http://127.0.0.1:{port}/api/ping"), 5).unwrap();
        assert_eq!(metrics.sample_count, Some(5));
        assert!(metrics.p50_ms.is_some());
        assert!(metrics.p95_ms.is_some());
        assert_eq!(metrics.error_rate_pct, Some(0.0));
        assert_eq!(metrics.payload_bytes, Some(11));
        assert!(hotspots.is_empty());
    }

    #[test]
    fn loopback_http_perf_probe_counts_5xx_once_and_never_pollutes_success_latencies() {
        // 1) 100% HTTP 500 must report exact sample_count, 100.0% error rate, and None latencies
        let mock_err = TcpListener::bind("127.0.0.1:0").unwrap();
        let err_port = mock_err.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in mock_err.incoming().flatten().take(5) {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail");
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });
        let (m_err, hs_err) = probe_loopback_http_perf(&format!("http://127.0.0.1:{err_port}/api/boom"), 4).unwrap();
        assert_eq!(m_err.sample_count, Some(4));
        assert_eq!(m_err.error_rate_pct, Some(100.0));
        assert!(m_err.p50_ms.is_none());
        assert!(m_err.p95_ms.is_none());
        assert!(hs_err.iter().any(|h| h.kind == "http_errors"));

        // 2) Mixed 200 + 500 (1 warmup + 2 ok + 2 err) => sample_count=4, error_rate=50.0%
        let mock_mix = TcpListener::bind("127.0.0.1:0").unwrap();
        let mix_port = mock_mix.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (idx, mut stream) in mock_mix.incoming().flatten().take(5).enumerate() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let resp = if idx == 0 || idx % 2 == 1 {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".as_slice()
                } else {
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr".as_slice()
                };
                let _ = stream.write_all(resp);
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });
        let (m_mix, _) = probe_loopback_http_perf(&format!("http://127.0.0.1:{mix_port}/api/mix"), 4).unwrap();
        assert_eq!(m_mix.sample_count, Some(4));
        assert_eq!(m_mix.error_rate_pct, Some(50.0));
        assert!(m_mix.p50_ms.is_some());

        // 3) Stalled body read exceeding 4s socket timeout must count as error (never silent Ok)
        let mock_stall = TcpListener::bind("127.0.0.1:0").unwrap();
        let stall_port = mock_stall.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in mock_stall.incoming().flatten().take(4) {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhi");
                let _ = stream.flush();
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        assert!(probe_loopback_http_perf(&format!("http://127.0.0.1:{stall_port}/api/stall"), 3).is_err());
    }
}
