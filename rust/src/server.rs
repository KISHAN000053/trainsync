use std::io::{self, Cursor, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::hub::{BroadcastHub, ClientSlot};
use crate::proto;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const MAX_HTTP_HEAD: usize = 8192;
// The listener sends 9-byte binary clock packets and WS control frames <=125 bytes.
const MAX_WS_CLIENT_PAYLOAD: usize = 125;
const MAX_CONNECTIONS: usize = crate::hub::MAX_CLIENTS + 16;
const HEADER_DEADLINE: Duration = Duration::from_secs(3);
const FRAME_DEADLINE: Duration = Duration::from_secs(3);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const PEER_TIMEOUT_MS: u64 = 15_000;

struct ConnectionPermit(Arc<AtomicUsize>);
impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct ServerHandle {
    port: u16,
    token: String,
    running: Arc<AtomicBool>,
    hub: Arc<BroadcastHub>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
}

impl ServerHandle {
    /// Starts the HTTP/1.1 + WebSocket server on `0.0.0.0:port`.
    /// Passing `port = 0` lets the OS assign an ephemeral port (useful for tests).
    pub fn start(port: u16, token: String, sample_rate: u32, channels: u8) -> io::Result<Self> {
        if token.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "room token is required"));
        }
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let actual_port = listener.local_addr()?.port();
        let hub = Arc::new(BroadcastHub::new(sample_rate, channels));
        let running = Arc::new(AtomicBool::new(true));
        let token_arc = Arc::new(token.clone());

        let hub_bg = Arc::clone(&hub);
        let running_bg = Arc::clone(&running);
        let token_bg = Arc::clone(&token_arc);

        let accept_thread = thread::Builder::new()
            .name("trainsync-accept".to_string())
            .spawn(move || {
                accept_loop(listener, hub_bg, running_bg, token_bg);
            })?;

        Ok(Self {
            port: actual_port,
            token,
            running,
            hub,
            accept_thread: Mutex::new(Some(accept_thread)),
        })
    }

    #[inline]
    pub fn port(&self) -> u16 {
        self.port
    }

    #[inline]
    pub fn token(&self) -> &str {
        &self.token
    }

    #[inline]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    #[inline]
    pub fn hub(&self) -> &Arc<BroadcastHub> {
        &self.hub
    }

    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        self.hub.close_all();

        // Wake the blocking `accept()` call with a fast loopback connection.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));

        if let Some(handle) = self
            .accept_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn peer_is_local(peer: SocketAddr) -> bool {
    match peer.ip() {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback(),
        std::net::IpAddr::V6(_) => false, // current server is IPv4-only
    }
}

fn accept_loop(listener: TcpListener, hub: Arc<BroadcastHub>, running: Arc<AtomicBool>, token: Arc<String>) {
    let connections = Arc::new(AtomicUsize::new(0));
    while running.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, peer_addr)) => {
                if !running.load(Ordering::Acquire) {
                    let _ = stream.shutdown(Shutdown::Both);
                    break;
                }
                if !peer_is_local(peer_addr) {
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                // Only the accept thread increments; workers only release permits.
                if connections.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                connections.fetch_add(1, Ordering::AcqRel);
                let permit = ConnectionPermit(Arc::clone(&connections));
                let hub_c = Arc::clone(&hub);
                let running_c = Arc::clone(&running);
                let token_c = Arc::clone(&token);
                let _ = thread::Builder::new()
                    .name("trainsync-conn".to_string())
                    .spawn(move || {
                        let _permit = permit;
                        handle_connection(stream, peer_addr, hub_c, running_c, token_c);
                    });
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                if !running.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

struct ParsedRequest {
    method: String,
    path: String,
    query: String,
    ws_key: Option<String>,
    host: Option<String>,
    origin: Option<String>,
    http_version: String,
    ws_version: Option<String>,
    connection_upgrade: bool,
    upgrade_ws: bool,
    leftover: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> io::Result<ParsedRequest> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    let deadline = Instant::now() + HEADER_DEADLINE;
    let header_end = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "http header deadline"));
        }
        stream.set_read_timeout(Some(remaining))?;
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof before headers"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            if pos > MAX_HTTP_HEAD {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "http headers too large"));
            }
            break pos;
        }
        if buf.len() > MAX_HTTP_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "http headers too large"));
        }
    };

    let head_str = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-utf8 headers"))?;
    let leftover = buf[header_end + 4..].to_vec();

    let mut lines = head_str.split("\r\n");
    let req_line = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing request line"))?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/");
    let http_version = parts.next().unwrap_or("").to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut ws_key = None;
    let mut host = None;
    let mut origin = None;
    let mut ws_version = None;
    let mut connection_upgrade = false;
    let mut upgrade_ws = false;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let name = name.trim();
            let val = val.trim();
            if name.eq_ignore_ascii_case("host") {
                if host.replace(val.to_string()).is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "duplicate Host"));
                }
            } else if name.eq_ignore_ascii_case("origin") {
                if origin.replace(val.to_string()).is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "duplicate Origin"));
                }
            } else if name.eq_ignore_ascii_case("sec-websocket-key") {
                if ws_key.replace(val.to_string()).is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "duplicate WS key"));
                }
            } else if name.eq_ignore_ascii_case("sec-websocket-version") {
                if ws_version.replace(val.to_string()).is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "duplicate WS version"));
                }
            } else if name.eq_ignore_ascii_case("connection") {
                connection_upgrade |= val.split(',').any(|part| part.trim().eq_ignore_ascii_case("upgrade"));
            } else if name.eq_ignore_ascii_case("upgrade") && val.eq_ignore_ascii_case("websocket") {
                upgrade_ws = true;
            }
        }
    }

    Ok(ParsedRequest {
        method,
        path,
        query,
        ws_key,
        host,
        origin,
        http_version,
        ws_version,
        connection_upgrade,
        upgrade_ws,
        leftover,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn token_matches(provided: &str, expected: &str) -> bool {
    if provided.len() != expected.len() { return false; }
    provided.bytes().zip(expected.bytes()).fold(0u8, |diff, (a,b)| diff | (a ^ b)) == 0
}

fn ws_key_valid(key: &str) -> bool {
    // RFC6455 key is a Base64-encoded 16-byte nonce: exactly 22 data chars and ==.
    let b = key.as_bytes();
    b.len() == 24 && b[22..] == *b"==" &&
        b[..22].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/') &&
        matches!(b[21], b'A' | b'Q' | b'g' | b'w')
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !head_only && !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

struct ClientGuard {
    hub: Arc<BroadcastHub>,
    slot: Arc<ClientSlot>,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.hub.unregister(self.slot.id);
    }
}

fn handle_connection(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    hub: Arc<BroadcastHub>,
    running: Arc<AtomicBool>,
    expected_token: Arc<String>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(2000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(2000)));

    let req = match read_http_request(&mut stream) {
        Ok(r) => r,
        Err(_) => return,
    };

    if !running.load(Ordering::Acquire) { return; }
    let is_head = req.method == "HEAD";
    if req.method != "GET" && !is_head {
        let _ = write_http_response(&mut stream, "405 Method Not Allowed", "text/plain", b"Method Not Allowed", false);
        return;
    }

    match req.path.as_str() {
        "/" | "/index.html" => {
            let _ = write_http_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
                is_head,
            );
        }
        "/health" => {
            let body = format!(
                "{{\"ok\":true,\"clients\":{},\"sampleRate\":{},\"channels\":{}}}",
                hub.connected_count(),
                hub.sample_rate(),
                hub.channels()
            );
            let _ = write_http_response(&mut stream, "200 OK", "application/json", body.as_bytes(), is_head);
        }
        "/check" => {
            if !expected_token.is_empty() {
                let provided = query_param(&req.query, "t").unwrap_or("");
                if !token_matches(provided, expected_token.as_str()) {
                    let _ = write_http_response(
                        &mut stream,
                        "403 Forbidden",
                        "application/json",
                        b"{\"ok\":false,\"error\":\"invalid_token\"}",
                        is_head,
                    );
                    return;
                }
            }
            let _ = write_http_response(&mut stream, "200 OK", "application/json", b"{\"ok\":true}", is_head);
        }
        "/ws" if !is_head => {
            // Browser listeners are served by this exact HTTP origin. Raw clients
            // may omit Origin, but still need the room token.
            if let Some(origin) = req.origin.as_deref() {
                let valid = req.host.as_deref().map_or(false, |host| {
                    origin.eq_ignore_ascii_case(&format!("http://{host}"))
                });
                if !valid {
                    let _ = write_http_response(&mut stream, "403 Forbidden", "text/plain", b"Invalid origin", false);
                    return;
                }
            }
            if !expected_token.is_empty() {
                let provided = query_param(&req.query, "t").unwrap_or("");
                if !token_matches(provided, expected_token.as_str()) {
                    let _ = write_http_response(&mut stream, "403 Forbidden", "text/plain", b"Invalid token", false);
                    return;
                }
            }

            let Some(ws_key) = req.ws_key.as_deref().filter(|key| {
                req.upgrade_ws && req.connection_upgrade && req.http_version == "HTTP/1.1"
                    && req.host.as_deref().is_some_and(|h| !h.is_empty())
                    && req.ws_version.as_deref() == Some("13") && ws_key_valid(key)
            }) else {
                let _ = write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    b"Expected WebSocket upgrade",
                    false,
                );
                return;
            };

            let Some(slot) = hub.try_register(peer_addr.to_string()) else {
                let _ = write_http_response(
                    &mut stream,
                    "503 Service Unavailable",
                    "text/plain",
                    b"Listener limit reached",
                    false,
                );
                return;
            };
            let guard = ClientGuard {
                hub: Arc::clone(&hub),
                slot: Arc::clone(&slot),
            };

            if !running.load(Ordering::Acquire) { return; }
            let accept = proto::compute_ws_accept(ws_key);
            let handshake = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if stream.write_all(handshake.as_bytes()).is_err() {
                return;
            }

            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(2000)));

            let hello = format!(
                "{{\"type\":\"hello\",\"sampleRate\":{},\"channels\":{},\"serverNowMs\":{}}}",
                hub.sample_rate(),
                hub.channels(),
                proto::now_epoch_ms()
            );
            let hello_frame = proto::encode_ws_text(&hello);
            if stream.write_all(&hello_frame).is_err() {
                return;
            }

            let Ok(write_clone) = stream.try_clone() else {
                return;
            };
            let write_stream = Arc::new(Mutex::new(write_clone));

            let writer_stream = Arc::clone(&write_stream);
            let writer_slot = Arc::clone(&slot);
            let writer_running = Arc::clone(&running);
            let last_seen = Arc::new(AtomicU64::new(proto::now_epoch_ms()));
            let writer_seen = Arc::clone(&last_seen);
            let writer_handle = thread::Builder::new()
                .name(format!("trainsync-w-{}", slot.id))
                .spawn(move || {
                    ws_writer_loop(writer_stream, writer_slot, writer_running, writer_seen);
                });

            let mut reader = Cursor::new(req.leftover).chain(stream.try_clone().unwrap_or(stream));
            ws_reader_loop(&mut reader, &write_stream, &slot, &running, &last_seen);

            slot.close();
            if let Ok(ws) = write_stream.lock() {
                let _ = ws.shutdown(Shutdown::Both);
            }
            if let Ok(h) = writer_handle {
                let _ = h.join();
            }
            drop(guard);
        }
        _ => {
            let _ = write_http_response(&mut stream, "404 Not Found", "text/plain", b"Not Found", is_head);
        }
    }
}

fn ws_writer_loop(
    write_stream: Arc<Mutex<TcpStream>>,
    slot: Arc<ClientSlot>,
    running: Arc<AtomicBool>,
    last_seen: Arc<AtomicU64>,
) {
    let wait_dur = Duration::from_millis(500);
    let mut last_ping = Instant::now();
    while running.load(Ordering::Acquire) {
        if proto::now_epoch_ms().saturating_sub(last_seen.load(Ordering::Acquire)) > PEER_TIMEOUT_MS {
            break;
        }
        // Heartbeat even during playback; an idle-only ping never detects a dead listener
        // when the host keeps broadcasting.
        if last_ping.elapsed() >= HEARTBEAT_INTERVAL {
            last_ping = Instant::now();
            let ping = proto::encode_ws_ping(b"hb");
            let mut stream = write_stream.lock().unwrap_or_else(|e| e.into_inner());
            if stream.write_all(&ping).is_err() { break; }
        }
        match slot.pop_frame_wait(wait_dur) {
            Ok(Some(frame)) => {
                let res = {
                    let mut stream = write_stream.lock().unwrap_or_else(|e| e.into_inner());
                    stream.write_all(&frame)
                };
                if res.is_err() { break; }
                slot.mark_sent();
            }
            Ok(None) => {}
            Err(()) => break,
        }
    }
    slot.close();
    if let Ok(stream) = write_stream.lock() {
        let _ = stream.shutdown(Shutdown::Both);
    }
}

// read_exact cannot resume a partially consumed frame after a socket timeout.
// Preserve partial fragments, but put a firm deadline on a stalled frame.
struct FrameRead<'a, R> {
    reader: &'a mut R,
    started: Option<Instant>,
}

impl<R: Read> Read for FrameRead<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.started.is_some_and(|t| t.elapsed() >= FRAME_DEADLINE) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "websocket frame deadline"));
            }
            match self.reader.read(buf) {
                Ok(n) => {
                    if n > 0 && self.started.is_none() {
                        self.started = Some(Instant::now());
                    }
                    return Ok(n);
                }
                Err(err) if matches!(err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
                    && self.started.is_some() => continue,
                Err(err) => return Err(err),
            }
        }
    }
}

fn ws_reader_loop<R: Read>(
    reader: &mut R,
    write_stream: &Arc<Mutex<TcpStream>>,
    slot: &Arc<ClientSlot>,
    running: &Arc<AtomicBool>,
    last_seen: &AtomicU64,
) {
    while running.load(Ordering::Acquire) && !slot.is_closed() {
        let mut frame_reader = FrameRead { reader, started: None };
        match proto::read_client_ws_frame(&mut frame_reader, MAX_WS_CLIENT_PAYLOAD) {
            Ok(frame) => {
                last_seen.store(proto::now_epoch_ms(), Ordering::Release);
                match frame.opcode {
                proto::OP_BINARY => {
                    if let Some(pong_pkt) = proto::build_clock_sync_pong(&frame.payload, proto::now_epoch_ms()) {
                        let ws_pong = proto::encode_ws_binary(&pong_pkt);
                        let mut stream = match write_stream.lock() {
                            Ok(g) => g,
                            Err(e) => e.into_inner(),
                        };
                        if stream.write_all(&ws_pong).is_err() {
                            break;
                        }
                    }
                }
                proto::OP_PING => {
                    let ws_pong = proto::encode_ws_pong(&frame.payload);
                    let mut stream = match write_stream.lock() {
                        Ok(g) => g,
                        Err(e) => e.into_inner(),
                    };
                    if stream.write_all(&ws_pong).is_err() {
                        break;
                    }
                }
                proto::OP_CLOSE => {
                    let close_frame = proto::encode_ws_close(1000, "");
                    if let Ok(mut stream) = write_stream.lock() {
                        let _ = stream.write_all(&close_frame);
                    }
                    break;
                }
                proto::OP_TEXT | proto::OP_PONG | proto::OP_CONTINUATION => {}
                _ => break,
                }
            },
            Err(err) if err.kind() == io::ErrorKind::WouldBlock || err.kind() == io::ErrorKind::TimedOut => {
                continue;
            }
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    fn connect_ws(port: u16, path_with_query: &str) -> (BufReader<TcpStream>, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();

        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let req = format!(
            "GET {path_with_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();

        let mut reader = BufReader::new(stream);
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            reader.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
            if head.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let head_str = String::from_utf8(head).unwrap();
        assert!(head_str.starts_with("HTTP/1.1 101"), "unexpected handshake: {head_str}");
        assert!(head_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        // First frame must be the hello JSON text frame
        let hello = proto::read_ws_frame(&mut reader, 4096).unwrap();
        assert_eq!(hello.opcode, proto::OP_TEXT);
        let hello_text = String::from_utf8(hello.payload).unwrap();
        assert!(hello_text.contains("\"type\":\"hello\""));
        (reader, hello_text)
    }

    #[test]
    fn http_endpoints_and_token_validation() {
        let srv = ServerHandle::start(0, "SECRET99".to_string(), 48_000, 2).unwrap();
        let port = srv.port();

        // GET /
        let mut s1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s1.write_all(b"GET /?t=SECRET99 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp1 = String::new();
        s1.read_to_string(&mut resp1).unwrap();
        assert!(resp1.starts_with("HTTP/1.1 200 OK"));
        assert!(resp1.contains("TrainSync"));

        // GET /health
        let mut s2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp2 = String::new();
        s2.read_to_string(&mut resp2).unwrap();
        assert!(resp2.contains("{\"ok\":true,\"clients\":0,\"sampleRate\":48000,\"channels\":2}"));

        // GET /check with bad token -> 403, valid token -> 200
        let mut s2b = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2b.write_all(b"GET /check?t=WRONG HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp2b = String::new();
        s2b.read_to_string(&mut resp2b).unwrap();
        assert!(resp2b.starts_with("HTTP/1.1 403 Forbidden"));

        let mut s2c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2c.write_all(b"GET /check?t=SECRET99 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp2c = String::new();
        s2c.read_to_string(&mut resp2c).unwrap();
        assert!(resp2c.starts_with("HTTP/1.1 200 OK"));

        // HEAD /health -> 200 with Content-Length and empty body
        let mut s2d = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2d.write_all(b"HEAD /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp2d = String::new();
        s2d.read_to_string(&mut resp2d).unwrap();
        assert!(resp2d.starts_with("HTTP/1.1 200 OK"));
        assert!(resp2d.ends_with("\r\n\r\n"));

        // GET /ws with bad token -> 403
        let mut s3 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s3.write_all(
            b"GET /ws?t=WRONG HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        )
        .unwrap();
        let mut resp3 = String::new();
        s3.read_to_string(&mut resp3).unwrap();
        assert!(resp3.starts_with("HTTP/1.1 403 Forbidden"));

        srv.stop();
    }

    fn first_http_line(port: u16, req: &[u8]) -> String {
        use std::io::BufRead;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.write_all(req).unwrap();
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).unwrap();
        response
    }

    #[test]
    fn websocket_requires_valid_upgrade_headers() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        for bad in [
            &b"GET /ws?t=TOK42 HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"[..],
            &b"GET /ws?t=TOK42 HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 12\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"[..],
            &b"GET /ws?t=TOK42 HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: bad\r\n\r\n"[..],
        ] {
            let line = first_http_line(srv.port(), bad);
            assert!(line.starts_with("HTTP/1.1 400"), "malformed upgrade accepted: {line}");
        }
    }

    #[test]
    fn websocket_rejects_missing_empty_and_duplicate_host_headers() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        // Otherwise valid upgrade: independently exercise Host presence and ambiguity.
        for host in ["", "Host: \r\n", "Host: localhost\r\nHost: other.local\r\n"] {
            let req = format!("GET /ws?t=TOK42 HTTP/1.1\r\n{host}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n");
            let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            stream.write_all(req.as_bytes()).unwrap();
            let mut line = String::new();
            use std::io::BufRead;
            match BufReader::new(stream).read_line(&mut line) {
                Ok(_) => {},
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {},
                Err(e) => panic!("unexpected upgrade response: {e}"),
            }
            assert!(line.is_empty() || line.starts_with("HTTP/1.1 400"),
                "malformed Host accepted: {line}");
            assert_eq!(srv.hub().connected_count(), 0);
        }
        let (_stream, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        assert_eq!(srv.hub().connected_count(), 1);
    }

    #[test]
    fn peer_addresses_and_token_policy() {
        for ip in ["127.0.0.1:3000", "192.168.43.3:3000", "10.1.2.3:3000", "172.16.4.5:3000"] {
            assert!(peer_is_local(ip.parse().unwrap()));
        }
        for ip in ["203.0.113.5:3000", "100.64.0.1:3000", "169.254.4.5:3000", "[::1]:3000"] {
            assert!(!peer_is_local(ip.parse().unwrap()));
        }
        assert!(token_matches("ABCDE", "ABCDE"));
        assert!(!token_matches("ABCDE", "ABCDF"));
        assert!(!token_matches("ABCD", "ABCDE"));
    }

    #[test]
    fn slowly_trickling_header_has_absolute_deadline() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.write_all(b"G").unwrap();
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(1100));
            let _ = stream.write_all(b"E");
        }
        let mut response = Vec::new();
        match stream.read_to_end(&mut response) {
            Ok(_) => {},
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {},
            Err(e) => panic!("trickle header not closed at absolute deadline: {e}"),
        }
        assert!(!response.starts_with(b"HTTP/1.1 200"));
    }

    #[test]
    fn invite_page_has_privacy_headers() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.write_all(b"GET /?t=TOK42 HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.contains("Referrer-Policy: no-referrer"));
        assert!(response.contains("X-Frame-Options: DENY"));
    }

    #[test]
    fn browser_origin_cannot_cross_rooms() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.write_all(b"GET /ws?t=TOK42 HTTP/1.1\r\nHost: localhost\r\nOrigin: http://different.local\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 403"));
        assert_eq!(srv.hub().connected_count(), 0);
    }

    #[test]
    fn empty_room_token_is_rejected() {
        assert!(ServerHandle::start(0, String::new(), 48_000, 2).is_err());
    }

    #[test]
    fn connection_limit_rejects_pending_sockets_and_recovers() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut pending = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
            stream.write_all(b"G").unwrap();
            pending.push(stream);
        }
        thread::sleep(Duration::from_millis(100));
        let mut refused = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        refused.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let _ = refused.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let mut data = Vec::new();
        match refused.read_to_end(&mut data) {
            Ok(_) => {},
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {},
            Err(e) => panic!("connection was not promptly refused: {e}"),
        }
        assert!(!data.starts_with(b"HTTP/1.1 200"));
        drop(pending);
        thread::sleep(Duration::from_millis(100));
        let (_stream, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        assert_eq!(srv.hub().connected_count(), 1);
    }

    #[test]
    fn eight_listeners_receive_realtime_audio_and_rejoin() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut readers = Vec::new();
        for _ in 0..crate::hub::MAX_CLIENTS {
            readers.push(connect_ws(srv.port(), "/ws?t=TOK42").0);
        }
        let mut ninth = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        ninth.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        ninth.write_all(b"GET /ws?t=TOK42 HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
        let mut denied = String::new();
        ninth.read_to_string(&mut denied).unwrap();
        assert!(denied.starts_with("HTTP/1.1 503"));
        let frames = 300;
        let handles: Vec<_> = readers.into_iter().map(|mut reader| thread::spawn(move || {
            for expected in 1..=frames {
                let f = proto::read_ws_frame(&mut reader, 4096).unwrap();
                assert_eq!(f.payload[0], proto::MSG_AUDIO);
                assert_eq!(u32::from_le_bytes(f.payload[1..5].try_into().unwrap()), expected);
                assert_eq!(f.payload.len(), 1938);
            }
        })).collect();
        let start = Instant::now();
        let pcm = vec![0u8; 1920]; // 10ms of stereo 48kHz PCM
        for i in 0..frames {
            srv.hub().push_audio_frame(&pcm, proto::now_epoch_ms());
            thread::sleep((start + Duration::from_millis((i as u64 + 1) * 10)).saturating_duration_since(Instant::now()));
        }
        for h in handles { h.join().unwrap(); }
        let deadline = Instant::now() + Duration::from_secs(3);
        while srv.hub().connected_count() != 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(srv.hub().connected_count(), 0);
        let (_new, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        assert_eq!(srv.hub().connected_count(), 1);
    }

    #[test]
    fn slow_socket_does_not_block_fast_peer() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let (_slow, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        let (mut fast, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        let frames = 1600u32;
        let reader = thread::spawn(move || {
            let mut last_seq = 0;
            let mut received = 0;
            loop {
                let f = proto::read_ws_frame(&mut fast, 32768).unwrap();
                if f.opcode == proto::OP_PING {
                    fast.get_mut().write_all(&proto::encode_ws_frame_masked(true, proto::OP_PONG, &f.payload, [1,2,3,4])).unwrap();
                    continue;
                }
                let seq = u32::from_le_bytes(f.payload[1..5].try_into().unwrap());
                assert!(seq > last_seq);
                last_seq = seq;
                received += 1;
                if seq == frames { break; }
            }
            received
        });
        // Intentional accelerated pressure: 26MB, much faster than real 1920-byte/10ms PCM.
        let payload = vec![0u8; 16_384];
        let started = Instant::now();
        for i in 1..=frames {
            srv.hub().push_audio_frame(&payload, proto::now_epoch_ms());
            thread::sleep((started + Duration::from_millis(i as u64 * 2)).saturating_duration_since(Instant::now()));
        }
        assert!(started.elapsed() < Duration::from_secs(7), "host was blocked by slow peer");
        assert!(reader.join().unwrap() > frames * 9 / 10);
        let stats = srv.hub().snapshot_stats();
        assert!(stats.clients.iter().find(|c| c.id == 1).map_or(true, |c| c.frames_dropped > 0));
    }

    #[test]
    fn delayed_frame_fragments_keep_clock_sync() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let (mut client, _) = connect_ws(srv.port(), "/ws?t=TOK42");
        let mut ping = [0u8; 9];
        ping[0] = proto::MSG_CLOCK_PING;
        ping[1..].copy_from_slice(&1234u64.to_le_bytes());
        let frame = proto::encode_ws_frame_masked(true, proto::OP_BINARY, &ping, [1,2,3,4]);
        client.get_mut().write_all(&frame[..1]).unwrap();
        thread::sleep(Duration::from_millis(1250));
        client.get_mut().write_all(&frame[1..]).unwrap();
        let pong = proto::read_ws_frame(&mut client, 4096).unwrap();
        assert_eq!(pong.opcode, proto::OP_BINARY);
        assert_eq!(pong.payload[0], proto::MSG_CLOCK_PONG);
        assert_eq!(u64::from_le_bytes(pong.payload[1..9].try_into().unwrap()), 1234);
    }

    #[test]
    fn oversized_complete_http_head_is_rejected() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut req = b"GET /health HTTP/1.1\r\nHost: localhost\r\nX-Padding: ".to_vec();
        req.resize(MAX_HTTP_HEAD + 1, b'x');
        req.extend_from_slice(b"\r\n\r\n");
        stream.write_all(&req).unwrap();
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response);
        assert!(!response.starts_with(b"HTTP/1.1 200"), "oversized head accepted");
    }

    #[test]
    fn four_simultaneous_ws_clients_receive_audio_and_clock_sync() {
        let srv = ServerHandle::start(0, "TOK42".to_string(), 48_000, 2).unwrap();
        let port = srv.port();

        let mut clients = Vec::new();
        for _ in 0..4 {
            let (reader, hello) = connect_ws(port, "/ws?t=TOK42");
            assert!(hello.contains("\"sampleRate\":48000"));
            assert!(hello.contains("\"channels\":2"));
            clients.push(reader);
        }

        // Wait briefly for server threads to settle
        for _ in 0..20 {
            if srv.hub().connected_count() == 4 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(srv.hub().connected_count(), 4);

        // Client 0 sends a clock-sync 0x02 ping and receives 0x03 pong
        let client_ts = 55_667_788u64;
        let mut ping_pkt = [0u8; 9];
        ping_pkt[0] = proto::MSG_CLOCK_PING;
        ping_pkt[1..9].copy_from_slice(&client_ts.to_le_bytes());
        let masked_ping = proto::encode_ws_frame_masked(true, proto::OP_BINARY, &ping_pkt, [0xAA, 0xBB, 0xCC, 0xDD]);
        clients[0].get_mut().write_all(&masked_ping).unwrap();

        let pong_frame = proto::read_ws_frame(&mut clients[0], 4096).unwrap();
        assert_eq!(pong_frame.opcode, proto::OP_BINARY);
        assert_eq!(pong_frame.payload.len(), 17);
        assert_eq!(pong_frame.payload[0], proto::MSG_CLOCK_PONG);
        assert_eq!(u64::from_le_bytes(pong_frame.payload[1..9].try_into().unwrap()), client_ts);

        // Broadcast 5 PCM frames and verify all 4 clients receive every frame identically
        let frame_count = 5usize;
        for seq_idx in 0..frame_count {
            let pcm = vec![(seq_idx + 10) as u8; 128];
            srv.hub().push_audio_frame(&pcm, 9000 + seq_idx as u64);
        }

        let handles: Vec<_> = clients
            .into_iter()
            .map(|mut reader| {
                thread::spawn(move || {
                    for expected_idx in 0..frame_count {
                        let f = proto::read_ws_frame(&mut reader, 4096).unwrap();
                        assert_eq!(f.opcode, proto::OP_BINARY);
                        assert_eq!(f.payload[0], proto::MSG_AUDIO);
                        assert_eq!(u32::from_le_bytes(f.payload[1..5].try_into().unwrap()), (expected_idx + 1) as u32);
                        assert_eq!(u64::from_le_bytes(f.payload[5..13].try_into().unwrap()), 9000 + expected_idx as u64);
                        assert_eq!(u32::from_le_bytes(f.payload[13..17].try_into().unwrap()), 48_000);
                        assert_eq!(f.payload[17], 2);
                        assert_eq!(&f.payload[18..], &vec![(expected_idx + 10) as u8; 128][..]);
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        srv.stop();
        assert_eq!(srv.hub().connected_count(), 0);
    }
}
