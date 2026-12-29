//! A pretend Last.fm on 127.0.0.1 for tests, which must never contact the real one. It
//! records every request and answers it as the test says. Shared by the core's and the
//! app's tests (included with `#[path]`).

#![allow(dead_code)] // Each crate uses part of it.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Obviously made-up credentials.
pub const KEY: &str = "fake-api-key";
pub const SECRET: &str = "fake-shared-secret";
pub const TOKEN: &str = "fake-token";
pub const SESSION: &str = "fake-session-key";
pub const ACCOUNT: &str = "tester";

#[derive(Debug, Clone)]
pub struct Request {
    /// `POST`, and the path and query it was sent to.
    pub verb: String,
    pub target: String,
    /// Header names in lower case.
    pub headers: HashMap<String, String>,
    /// The form's fields, decoded.
    pub params: BTreeMap<String, String>,
}

impl Request {
    pub fn method(&self) -> &str {
        self.get("method")
    }

    /// A field, or `""`.
    pub fn get(&self, name: &str) -> &str {
        self.params.get(name).map_or("", String::as_str)
    }

    /// The Titles of the Plays in a scrobble, in order.
    pub fn titles(&self) -> Vec<&str> {
        (0..)
            .map_while(|i| self.params.get(&format!("track[{i}]")))
            .map(String::as_str)
            .collect()
    }
}

pub enum Reply {
    /// A status and a body.
    Body(u16, String),
    /// "Slow down", with its `Retry-After` in seconds.
    RetryAfter(u16, String, u64),
    /// The connection drops after the request arrived.
    Drop,
    /// No answer comes for this long, then the connection drops.
    Hang(Duration),
}

pub fn error(status: u16, code: i64) -> Reply {
    Reply::Body(
        status,
        format!(r#"{{"error":{code},"message":"made up for the test"}}"#),
    )
}

/// An "ok" to a scrobble: each Play's ignored code (0 for accepted). As the real one, one
/// Play is an object and several a list.
pub fn scrobbles(codes: &[i64]) -> Reply {
    let items: Vec<String> = codes
        .iter()
        .map(|code| {
            format!(
                r##"{{"artist":{{"corrected":"0","#text":"A"}},"ignoredMessage":{{"code":"{code}","#text":""}}}}"##
            )
        })
        .collect();
    let ignored = codes.iter().filter(|c| **c != 0).count();
    let listed = match items.as_slice() {
        [one] => one.clone(),
        several => format!("[{}]", several.join(",")),
    };
    Reply::Body(
        200,
        format!(
            r#"{{"scrobbles":{{"@attr":{{"accepted":{},"ignored":{ignored}}},"scrobble":{listed}}}}}"#,
            codes.len() - ignored
        ),
    )
}

/// A Last.fm where everything works and access is allowed at once.
pub fn working(request: &Request) -> Reply {
    match request.method() {
        "auth.getToken" => Reply::Body(200, format!(r#"{{"token":"{TOKEN}"}}"#)),
        "auth.getSession" => session(ACCOUNT),
        "track.scrobble" => scrobbles(&vec![0; request.titles().len()]),
        "track.updateNowPlaying" => Reply::Body(200, r#"{"nowplaying":{}}"#.into()),
        _ => error(400, 3),
    }
}

pub fn session(account: &str) -> Reply {
    Reply::Body(
        200,
        format!(r#"{{"session":{{"subscriber":0,"name":"{account}","key":"{SESSION}"}}}}"#),
    )
}

type Answer = Box<dyn Fn(&Request) -> Reply + Send + Sync>;

pub struct FakeLastfm {
    pub address: String,
    seen: Arc<Mutex<Vec<Request>>>,
    reply: Arc<Mutex<Arc<Answer>>>,
}

impl FakeLastfm {
    pub fn start(reply: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let fake = Self {
            address: format!("http://{}/2.0/", listener.local_addr().unwrap()),
            seen: Arc::default(),
            reply: Arc::new(Mutex::new(Arc::new(Box::new(reply)))),
        };
        let (seen, reply) = (Arc::clone(&fake.seen), Arc::clone(&fake.reply));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, reply) = (Arc::clone(&seen), Arc::clone(&reply));
                std::thread::spawn(move || {
                    if let Some(request) = read(&stream) {
                        seen.lock().unwrap().push(request.clone());
                        let answer = Arc::clone(&reply.lock().unwrap());
                        write(stream, answer(&request));
                    }
                });
            }
        });
        fake
    }

    /// Answers differently from now on.
    pub fn answer(&self, reply: impl Fn(&Request) -> Reply + Send + Sync + 'static) {
        *self.reply.lock().unwrap() = Arc::new(Box::new(reply));
    }

    /// The requests so far.
    pub fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    pub fn seen_of(&self, method: &str) -> Vec<Request> {
        let mut seen = self.seen();
        seen.retain(|r| r.method() == method);
        seen
    }

    /// Waits until `want` holds for the requests of a method.
    pub fn wait_for(&self, method: &str, want: impl Fn(&[Request]) -> bool) -> Vec<Request> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let seen = self.seen_of(method);
            if want(&seen) {
                return seen;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {method}: {seen:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn read(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let (verb, target) = (words.next()?.to_owned(), words.next()?.to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.split_once(':') else {
            break;
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let params = String::from_utf8(body)
        .ok()?
        .split('&')
        .filter_map(|field| field.split_once('='))
        .map(|(name, value)| (decode(name), decode(value)))
        .collect();
    Some(Request {
        verb,
        target,
        headers,
        params,
    })
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        match first {
            b'%' => {
                let hex = std::str::from_utf8(&tail[..2]).unwrap();
                bytes.push(u8::from_str_radix(hex, 16).unwrap());
                rest = &tail[2..];
            }
            b'+' => bytes.push(b' '),
            other => bytes.push(*other),
        }
    }
    String::from_utf8(bytes).unwrap()
}

fn write(mut stream: TcpStream, reply: Reply) {
    let (status, body, retry_after) = match reply {
        Reply::Body(status, body) => (status, body, String::new()),
        Reply::RetryAfter(status, body, seconds) => {
            (status, body, format!("Retry-After: {seconds}\r\n"))
        }
        Reply::Drop => return,
        Reply::Hang(time) => return std::thread::sleep(time),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{retry_after}Connection: close\r\n\r\n{body}",
        body.len()
    );
}
