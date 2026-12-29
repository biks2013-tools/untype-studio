//! A tiny scripted HTTP/1.1 server on 127.0.0.1 (`std::net` only).
//!
//! It serves one connection per [`Script`], in order: reads one request
//! (head, then `Content-Length` bytes of body), records it, then plays the
//! script's steps as raw bytes — status line and headers included, so a
//! script decides about chunking, lengths and where the bytes are cut.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub enum Step {
    /// Write these bytes (one `write`, then flush).
    Send(Vec<u8>),
    /// Wait this many milliseconds.
    Sleep(u64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Finish {
    /// Close the connection after the last step.
    Close,
    /// Keep the connection open until the client closes it (at most 10 s).
    Hold,
    /// Close with a TCP reset instead of an orderly shutdown.
    Reset,
}

#[derive(Debug, Clone)]
pub struct Script {
    pub steps: Vec<Step>,
    pub finish: Finish,
}

impl Script {
    pub fn new(steps: Vec<Step>, finish: Finish) -> Script {
        Script { steps, finish }
    }

    /// One response sent in the given pieces, 20 ms apart, then closed.
    pub fn pieces(pieces: &[&[u8]]) -> Script {
        let mut steps = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            if index > 0 {
                steps.push(Step::Sleep(20));
            }
            steps.push(Step::Send(piece.to_vec()));
        }
        Script { steps, finish: Finish::Close }
    }
}

/// One request as the server received it.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    /// Path and query, as on the request line.
    pub target: String,
    pub version: String,
    /// Names as sent.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// For `Finish::Hold`: the client closed the connection.
    pub closed_by_client: Option<bool>,
}

/// Headers each HTTP stack adds on its own; they are recorded in the
/// fixtures' `otherHeaders` but not compared.
const STACK_HEADERS: [&str; 4] = ["user-agent", "accept-language", "accept-encoding", "connection"];

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The comparable form: header names in lower case, the port replaced
    /// by `PORT`, the body parsed (member order is not kept by Swift).
    pub fn normalized(&self, port: u16) -> Value {
        let mut headers = serde_json::Map::new();
        let mut other = serde_json::Map::new();
        let mut names: Vec<&(String, String)> = self.headers.iter().collect();
        names.sort();
        for (name, value) in names {
            let name = name.to_ascii_lowercase();
            let value = value.replace(&format!(":{port}"), ":PORT");
            if STACK_HEADERS.contains(&name.as_str()) {
                other.insert(name, Value::String(value));
            } else {
                assert!(headers.insert(name.clone(), Value::String(value)).is_none(), "header {name} sent twice");
            }
        }
        let body: Value = match serde_json::from_slice(&self.body) {
            Ok(parsed) => parsed,
            Err(_) => json!({ "notJSON": String::from_utf8_lossy(&self.body) }),
        };
        let mut object = json!({
            "method": self.method,
            "target": self.target,
            "version": self.version,
            "headers": headers,
            "otherHeaders": other,
            "body": body,
        });
        if let Some(closed) = self.closed_by_client {
            object["closedByClient"] = json!(closed);
        }
        object
    }
}

pub struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Vec<Recorded>>,
}

impl Server {
    pub fn start(scripts: Vec<Script>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || serve(listener, scripts, stop))
        };
        Server { port, stop, thread }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>`.
    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Waits for the connections being served, stops accepting and returns
    /// the requests received, in order.
    pub fn finish(self) -> Vec<Recorded> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().expect("server thread")
    }
}

fn serve(listener: TcpListener, scripts: Vec<Script>, stop: Arc<AtomicBool>) -> Vec<Recorded> {
    let mut recorded = Vec::new();
    let mut scripts = scripts.into_iter();
    let mut next = scripts.next();
    while let Some(script) = next.take() {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                if let Some(request) = play(stream, &script) {
                    recorded.push(request);
                }
                next = scripts.next();
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
                next = Some(script);
            }
            Err(error) => panic!("accept: {error}"),
        }
    }
    recorded
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut data = Vec::new();
    let mut buffer = [0u8; 65536];
    let head_end = loop {
        if let Some(index) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break index;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(n) => data.extend_from_slice(&buffer[..n]),
        }
        // Not HTTP (a TLS hello, say): give up once it is clear.
        if data.len() > 16 && !data.iter().take(16).all(|b| b.is_ascii_graphic() || *b == b' ') {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.splitn(3, ' ');
    let method = request_line.next()?.to_string();
    let target = request_line.next()?.to_string();
    let version = request_line.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_string(), value.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(n) => body.extend_from_slice(&buffer[..n]),
        }
    }
    Some(Recorded { method, target, version, headers, body, closed_by_client: None })
}

fn play(mut stream: TcpStream, script: &Script) -> Option<Recorded> {
    let _ = stream.set_nodelay(true);
    let mut request = read_request(&mut stream);
    for step in &script.steps {
        match step {
            Step::Send(bytes) => {
                if stream.write_all(bytes).and_then(|_| stream.flush()).is_err() {
                    break;
                }
            }
            Step::Sleep(ms) => std::thread::sleep(Duration::from_millis(*ms)),
        }
    }
    match script.finish {
        Finish::Close => {
            let _ = stream.shutdown(Shutdown::Both);
        }
        Finish::Reset => {
            // SO_LINGER 0: closing sends RST.
            let _ = set_linger_zero(&stream);
            drop(stream);
        }
        Finish::Hold => {
            stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut buffer = [0u8; 1024];
            let mut closed = false;
            while Instant::now() < deadline {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(_) => {}
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            if let Some(request) = request.as_mut() {
                request.closed_by_client = Some(closed);
            }
        }
    }
    request
}

fn set_linger_zero(stream: &TcpStream) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    #[repr(C)]
    struct Linger {
        l_onoff: i32,
        l_linger: i32,
    }
    unsafe extern "C" {
        fn setsockopt(socket: i32, level: i32, name: i32, value: *const Linger, len: u32) -> i32;
    }
    // macOS: SOL_SOCKET 0xffff, SO_LINGER 0x0080.
    let linger = Linger { l_onoff: 1, l_linger: 0 };
    // SAFETY: a valid socket and a correctly sized option value.
    let result = unsafe { setsockopt(stream.as_raw_fd(), 0xffff, 0x0080, &linger, 8) };
    if result == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// HTTP chunked framing of `data` as one chunk.
pub fn chunk(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// The last chunk.
pub const LAST_CHUNK: &[u8] = b"0\r\n\r\n";

/// Head of a chunked `text/event-stream` 200 response.
pub const SSE_HEAD: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n";

/// A complete response with a `Content-Length` body.
pub fn response(status: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out =
        format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n", body.len())
            .into_bytes();
    out.extend_from_slice(body);
    out
}
