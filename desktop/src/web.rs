//! The `OrbitWeb` module: the network under orbit's `fetch`,
//! `XMLHttpRequest` and `WebSocket` (src/web). JS starts an exchange with an
//! id it chose and hears it through events carrying that id:
//!
//! - `httpResponse` {status, statusText, url, redirected, headers}, then the
//!   body as the request's `mode` asks (`httpData`, `httpProgress`,
//!   `httpComplete`), or `httpError` {message, timeout} at any point;
//! - `socketOpen`, `socketMessage`, `socketError`, `socketClose`.
//!
//! The same contract as OrbitWebModule.kt, redirects and cookies included;
//! here the cookies that say until when they last are kept, encrypted.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD};
use cookie_store::{CookieStore, RawCookie};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::{redirect, Client, Method, Response, StatusCode, Url, Version};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::modules::{Emit, Module};
use crate::vault;
use crate::worker::Worker;

/// Headers a redirect to another origin drops, as OrbitWebModule.kt says.
const CREDENTIALS: [&str; 5] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-xsrf-token",
    "x-csrf-token",
];
const MAX_REDIRECTS: usize = 20;
/// How long a server has to answer our close.
const CLOSING: Duration = Duration::from_secs(10);

pub struct Web {
    shared: Arc<Shared>,
    runtime: tokio::runtime::Runtime,
}

struct Shared {
    emit: Emit,
    client: Client,
    /// HTTP/1.1 only: a WebSocket's handshake has no HTTP/2 form here.
    upgrades: Client,
    cookies: Mutex<Jar>,
    /// Set once the cookies of the runs before are in the jar.
    recalled: tokio::sync::OnceCell<()>,
    keeper: Keeper,
    /// The requests in flight. Whoever takes one out reports its end.
    exchanges: Mutex<HashMap<i64, AbortHandle>>,
    sockets: Mutex<HashMap<i64, UnboundedSender<Order>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Web {
    pub fn new(emit: Emit) -> Result<Web, String> {
        let client = || {
            Client::builder()
                // Followed here, as a browser does.
                .redirect(redirect::Policy::none())
                .connect_timeout(Duration::from_secs(30))
                // Some servers refuse a request without one.
                .user_agent("orbit")
        };
        let build = |builder: reqwest::ClientBuilder| builder.build().map_err(|e| reason(&e));
        Ok(Web {
            shared: Arc::new(Shared {
                emit,
                client: build(client())?,
                upgrades: build(client().http1_only())?,
                cookies: Mutex::default(),
                recalled: tokio::sync::OnceCell::new(),
                keeper: Keeper::new().map_err(|e| e.to_string())?,
                exchanges: Mutex::default(),
                sockets: Mutex::default(),
            }),
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("orbit-web")
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?,
        })
    }

    fn request(&self, id: i64, spec: &Value) {
        let limit = spec["timeout"].as_f64().unwrap_or(0.0);
        let spec = Spec::read(spec);
        let shared = self.shared.clone();
        // Held until the exchange is listed: it cannot end before.
        let mut exchanges = lock(&self.shared.exchanges);
        let task = self.runtime.spawn(async move {
            let exchange = async {
                match spec {
                    Ok(spec) => shared.exchange(id, spec).await,
                    Err(error) => Err(error),
                }
            };
            let end = if limit > 0.0 {
                timeout(Duration::from_secs_f64(limit.min(1e10) / 1e3), exchange).await
            } else {
                Ok(exchange.await)
            };
            match end {
                Ok(Ok(complete)) => shared.end(id, "httpComplete", complete),
                Ok(Err(message)) => {
                    shared.end(
                        id,
                        "httpError",
                        json!({ "message": message, "timeout": false }),
                    );
                }
                Err(_) => {
                    let failure = json!({ "message": "timeout", "timeout": true });
                    shared.end(id, "httpError", failure);
                }
            }
        });
        exchanges.insert(id, task.abort_handle());
    }

    fn open(&self, id: i64, url: String, protocols: Vec<String>) {
        let (orders, inbox) = unbounded_channel();
        lock(&self.shared.sockets).insert(id, orders);
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let (code, reason, clean) = match shared.talk(id, &url, &protocols, inbox).await {
                Ok((code, reason)) => (code, reason, true),
                Err(message) => {
                    shared.send(id, "socketError", json!({ "message": message }));
                    (1006, String::new(), false)
                }
            };
            lock(&shared.sockets).remove(&id);
            let close = json!({ "code": code, "reason": reason, "clean": clean });
            shared.send(id, "socketClose", close);
        });
    }

    fn order(&self, id: i64, order: Order) {
        if let Some(orders) = lock(&self.shared.sockets).get(&id) {
            let _ = orders.send(order);
        }
    }
}

impl Module for Web {
    fn methods(&self) -> &'static [&'static str] {
        &[
            "request",
            "abort",
            "socketOpen",
            "socketSend",
            "socketClose",
            "randomBytes",
        ]
    }

    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        let arg = |at: usize| args.get(at).unwrap_or(&Value::Null);
        let text = |at: usize| arg(at).as_str().unwrap_or_default().to_owned();
        let id = arg(0).as_f64().ok_or("expected a number first")? as i64;
        match self.methods().get(method).copied() {
            Some("request") => self.request(id, arg(1)),
            Some("abort") => {
                if let Some(task) = lock(&self.shared.exchanges).remove(&id) {
                    task.abort();
                }
            }
            Some("socketOpen") => self.open(id, text(1), strings(arg(2))),
            Some("socketSend") => {
                let message = match arg(1)["text"].as_str() {
                    Some(text) => Message::text(text),
                    None => Message::binary(decode64(&arg(1)["base64"])?),
                };
                self.order(id, Order::Send(message));
            }
            Some("socketClose") => {
                let code = arg(1).as_u64().and_then(|code| u16::try_from(code).ok());
                self.order(id, Order::Close(code.unwrap_or(1000), text(2)));
            }
            Some("randomBytes") => {
                // What `crypto.getRandomValues` allows, and no more.
                let count = usize::try_from(id).ok().filter(|n| *n <= 65536);
                let mut bytes = vec![0; count.ok_or("too many random bytes")?];
                getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
                return Ok(BASE64_STANDARD.encode(bytes).into());
            }
            _ => return Err("no such method".to_owned()),
        }
        Ok(Value::Null)
    }
}

fn strings(value: &Value) -> Vec<String> {
    let items = value.as_array().into_iter().flatten();
    items
        .filter_map(|item| Some(item.as_str()?.to_owned()))
        .collect()
}

fn decode64(value: &Value) -> Result<Vec<u8>, String> {
    BASE64_STANDARD
        .decode(value.as_str().unwrap_or_default())
        .map_err(|e| e.to_string())
}

/// An error with what caused it: reqwest keeps "connection refused" below.
pub fn reason(error: &(dyn std::error::Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        let text = error.to_string();
        if !out.contains(&text) {
            out = format!("{out}: {text}");
        }
        cause = error.source();
    }
    out
}

/// Whether `url` still has the credentials an exchange began with.
fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// What JS asked for.
#[derive(Debug)]
struct Spec {
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: Option<Vec<u8>>,
    mode: String,
    credentials: bool,
    redirect: String,
}

impl Spec {
    /// JS checks the method and the headers; so does this, whatever JS sends.
    fn read(spec: &Value) -> Result<Spec, String> {
        let text = |name: &str| spec[name].as_str().unwrap_or_default().to_owned();
        let method = spec["method"].as_str().unwrap_or("GET");
        let forbidden = ["CONNECT", "TRACE", "TRACK"];
        let method = Method::from_bytes(method.as_bytes())
            .ok()
            .filter(|m| !forbidden.contains(&m.as_str().to_uppercase().as_str()))
            .ok_or("Invalid HTTP method")?;
        let url = Url::parse(&text("url")).map_err(|e| format!("Invalid URL: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("{} is not an HTTP URL", url.scheme()));
        }
        let mut headers = HeaderMap::new();
        for pair in spec["headers"].as_array().into_iter().flatten() {
            let (name, value) = (
                pair[0].as_str().unwrap_or(""),
                pair[1].as_str().unwrap_or(""),
            );
            let key = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "Invalid header name")?;
            let value = HeaderValue::from_bytes(value.as_bytes())
                .map_err(|_| format!("Invalid value for header '{name}'"))?;
            // Set from the body.
            if key != header::CONTENT_LENGTH {
                headers.append(key, value);
            }
        }
        let body = &spec["body"];
        let body = if body.is_null() {
            None
        } else if let Some(text) = body["text"].as_str() {
            Some(text.as_bytes().to_vec())
        } else if let Some(parts) = body["form"].as_array() {
            let (kind, bytes) = form(parts)?;
            headers.insert(header::CONTENT_TYPE, kind);
            Some(bytes)
        } else {
            Some(decode64(&body["base64"])?)
        };
        Ok(Spec {
            method,
            url,
            headers,
            body,
            mode: text("mode"),
            credentials: spec["credentials"].as_bool().unwrap_or(false),
            redirect: text("redirect"),
        })
    }
}

/// `multipart/form-data`: its content type and its bytes.
fn form(parts: &[Value]) -> Result<(HeaderValue, Vec<u8>), String> {
    // What a browser escapes in a name (HTML, multipart/form-data encoding).
    let quoted = |text: &str| {
        text.replace('"', "%22")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    };
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let boundary = format!("orbit-{:032x}", u128::from_ne_bytes(random));
    let mut out = Vec::new();
    for part in parts {
        let Some(name) = part["name"].as_str() else {
            continue;
        };
        let name = quoted(name);
        out.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"").bytes(),
        );
        if let Some(value) = part["value"].as_str() {
            out.extend(b"\r\n\r\n");
            out.extend(value.as_bytes());
        } else {
            let filename = quoted(part["filename"].as_str().unwrap_or("blob"));
            let kind = part["type"]
                .as_str()
                .filter(|kind| HeaderValue::from_str(kind).is_ok_and(|kind| !kind.is_empty()))
                .unwrap_or("application/octet-stream");
            out.extend(
                format!("; filename=\"{filename}\"\r\nContent-Type: {kind}\r\n\r\n").bytes(),
            );
            out.extend(match part["uri"].as_str() {
                Some(uri) => file(uri)?,
                None => decode64(&part["base64"])?,
            });
        }
        out.extend(b"\r\n");
    }
    out.extend(format!("--{boundary}--\r\n").bytes());
    let kind = HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"));
    Ok((kind.map_err(|e| e.to_string())?, out))
}

/// A form part from a `file:` URL or a path.
fn file(uri: &str) -> Result<Vec<u8>, String> {
    let path = Url::parse(uri)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .unwrap_or_else(|| uri.into());
    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

impl Shared {
    fn send(&self, id: i64, event: &str, mut payload: Value) {
        payload["id"] = id.into();
        (self.emit)(event, payload);
    }

    /// Before the first cookies are sent: those kept by the runs before.
    async fn recall(&self) {
        self.recalled
            .get_or_init(|| async {
                // It may wait for the user to unlock their keychain.
                let read = tokio::task::spawn_blocking(|| vault::read(COOKIES)).await;
                match read {
                    Ok(Ok(Some(kept))) => lock(&self.cookies).recall(&kept),
                    // Sealed with a key that is gone: they start over.
                    Ok(Ok(None) | Err(vault::Trouble::KeyGone)) | Err(_) => {}
                    Ok(Err(vault::Trouble::Failed(why))) => self.keeper.give_up(&why),
                }
            })
            .await;
    }

    fn take_cookies(&self, url: &Url, headers: &HeaderMap) {
        if !headers.contains_key(header::SET_COOKIE) {
            return;
        }
        let lasting = {
            let mut jar = lock(&self.cookies);
            let before = jar.lasting();
            jar.take(url, headers);
            Some(jar.lasting()).filter(|now| *now != before)
        };
        if let Some(lasting) = lasting {
            self.keeper.keep(lasting);
        }
    }

    /// The last event of an exchange, unless it was aborted.
    fn end(&self, id: i64, event: &str, payload: Value) {
        if lock(&self.exchanges).remove(&id).is_some() {
            self.send(id, event, payload);
        }
    }

    /// One request and the redirects it meets; `httpComplete`'s payload.
    async fn exchange(&self, id: i64, spec: Spec) -> Result<Value, String> {
        let Spec {
            mut method,
            mut url,
            mut headers,
            mut body,
            ..
        } = spec;
        for hop in 0..=MAX_REDIRECTS {
            let mut sent = headers.clone();
            if body.is_none() {
                sent.remove(header::CONTENT_TYPE);
            }
            if spec.credentials {
                self.recall().await;
                if let Some(cookies) = lock(&self.cookies).header(&url) {
                    sent.insert(header::COOKIE, cookies);
                }
            }
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .headers(sent);
            if let Some(body) = &body {
                request = request.body(body.clone());
            }
            let response = request.send().await.map_err(|e| reason(&e))?;
            if spec.credentials {
                self.take_cookies(&url, response.headers());
            }
            let status = response.status();
            let location = response.headers().get(header::LOCATION);
            let redirects = matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308);
            let Some(location) = location.filter(|_| redirects && spec.redirect != "manual") else {
                return self.deliver(id, &spec.mode, response, hop > 0).await;
            };
            let next = std::str::from_utf8(location.as_bytes())
                .ok()
                .and_then(|location| url.join(location).ok())
                .filter(|next| matches!(next.scheme(), "http" | "https"));
            let Some(next) = next.filter(|_| spec.redirect != "error") else {
                break;
            };
            let keep = matches!(status.as_u16(), 307 | 308)
                || (method != Method::POST && status != StatusCode::SEE_OTHER);
            if !keep {
                if method != Method::HEAD {
                    method = Method::GET;
                }
                body = None;
            }
            if !same_origin(&url, &next) {
                for name in CREDENTIALS {
                    headers.remove(name);
                }
            }
            url = next;
        }
        Err("redirect".to_owned())
    }

    async fn deliver(
        &self,
        id: i64,
        mode: &str,
        mut response: Response,
        redirected: bool,
    ) -> Result<Value, String> {
        let headers: Vec<Value> = response
            .headers()
            .iter()
            .map(|(name, value)| json!([name.as_str(), String::from_utf8_lossy(value.as_bytes())]))
            .collect();
        let status = response.status();
        let phrase = response.extensions().get::<hyper::ext::ReasonPhrase>();
        let status_text = match phrase {
            Some(phrase) => String::from_utf8_lossy(phrase.as_bytes()).into_owned(),
            // HTTP/2 has none.
            None if response.version() > Version::HTTP_11 => String::new(),
            None => status.canonical_reason().unwrap_or_default().to_owned(),
        };
        let head = json!({
            "status": status.as_u16(),
            "statusText": status_text,
            "url": response.url().as_str(),
            "redirected": redirected,
            "headers": headers,
        });
        self.send(id, "httpResponse", head);

        let total = response.content_length().map_or(-1, |n| n as i64);
        let (mut whole, mut loaded) = (Vec::new(), 0);
        while let Some(chunk) = response.chunk().await.map_err(|e| reason(&e))? {
            loaded += chunk.len();
            whole.extend_from_slice(&chunk);
            match mode {
                "text" => {
                    let text = take_text(&mut whole, false);
                    self.send(id, "httpData", json!({ "text": text, "loaded": loaded }));
                }
                "bytes" => {
                    let progress = json!({ "loaded": loaded, "total": total });
                    self.send(id, "httpProgress", progress);
                }
                _ => {}
            }
        }
        if mode == "text" {
            let tail = take_text(&mut whole, true);
            if !tail.is_empty() {
                self.send(id, "httpData", json!({ "text": tail, "loaded": loaded }));
            }
            return Ok(json!({}));
        }
        let bytes = if mode == "bytes" {
            whole
        } else {
            match String::from_utf8(whole) {
                Ok(text) => return Ok(json!({ "text": text })),
                Err(error) => error.into_bytes(),
            }
        };
        Ok(json!({ "base64": BASE64_STANDARD.encode(bytes) }))
    }
}

/// Decode what `bytes` holds of UTF-8, and keep a character cut short at its
/// end for the next chunk, unless this is the `last`.
fn take_text(bytes: &mut Vec<u8>, last: bool) -> String {
    let mut keep = 0;
    if !last {
        // A character is 4 bytes at most: 3 may wait for the next one.
        for cut in 1..=bytes.len().min(3) {
            let tail = &bytes[bytes.len() - cut..];
            if std::str::from_utf8(tail)
                .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none())
            {
                keep = cut;
            }
        }
    }
    let tail = bytes.split_off(bytes.len() - keep);
    let text = String::from_utf8_lossy(bytes).into_owned();
    *bytes = tail;
    text
}

const COOKIES: &str = "cookies";

/// Writes the cookies that last, one jar after the other, off the requests.
struct Keeper {
    worker: Worker,
    /// Without an id or a keychain, or if the user keeps theirs locked, the
    /// cookies live as long as the app. Said once, not asked again.
    off: Arc<AtomicBool>,
    /// The latest jar not written yet.
    next: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Keeper {
    fn new() -> std::io::Result<Keeper> {
        Ok(Keeper {
            worker: Worker::new("orbit-cookies")?,
            off: Arc::new(AtomicBool::new(crate::folders::id().is_none())),
            next: Arc::default(),
        })
    }

    fn give_up(&self, why: &str) {
        give_up(&self.off, why);
    }

    fn keep(&self, lasting: Vec<u8>) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        if lock(&self.next).replace(lasting).is_some() {
            return; // The write under way to its turn takes this one instead.
        }
        let (off, next) = (self.off.clone(), self.next.clone());
        self.worker.run(
            move || {
                let lasting = lock(&next).take();
                if let Some(lasting) = lasting.filter(|_| !off.load(Ordering::Acquire)) {
                    match vault::keep(COOKIES, &lasting) {
                        Ok(()) => {}
                        Err(vault::Trouble::KeyGone) => give_up(&off, "its key is gone"),
                        Err(vault::Trouble::Failed(why)) => give_up(&off, &why),
                    }
                }
                Ok(Value::Null)
            },
            Box::new(|_| {}),
        );
    }
}

fn give_up(off: &AtomicBool, why: &str) {
    if !off.swap(true, Ordering::AcqRel) {
        eprintln!("cookies are not kept after the app closes: {why}");
    }
}

/// Cookies as RFC 6265 keeps them.
#[derive(Default)]
struct Jar(CookieStore);

impl Jar {
    /// Those with a date to end on, not reached: a browser keeps no others.
    fn lasting(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // Into memory, of strings and dates: it has no way to fail.
        let _ = cookie_store::serde::json::save(&self.0, &mut out);
        out
    }

    fn recall(&mut self, kept: &[u8]) {
        if let Ok(store) = cookie_store::serde::json::load(kept) {
            self.0 = store;
        }
    }

    fn take(&mut self, url: &Url, headers: &HeaderMap) {
        for value in headers.get_all(header::SET_COOKIE) {
            let Ok(text) = std::str::from_utf8(value.as_bytes()) else {
                continue;
            };
            let Ok(mut cookie) = RawCookie::parse(text) else {
                continue;
            };
            // 5.3 step 5: a public suffix (`co.uk`) gets no cookie, unless it
            // is the very host that sets it, which then keeps it to itself.
            let domain = cookie.domain().map(str::to_lowercase);
            if let Some(domain) = domain.filter(|domain| public_suffix(domain)) {
                if url.host_str() != Some(domain.as_str()) {
                    continue;
                }
                cookie.unset_domain();
            }
            // One that does not match the host is refused there.
            let _ = self.0.insert_raw(&cookie, url);
        }
    }

    /// The `Cookie` header for `url`: longer paths first, as 5.4 asks.
    fn header(&self, url: &Url) -> Option<HeaderValue> {
        let mut found = self.0.matches(url);
        found.sort_by_key(|cookie| std::cmp::Reverse(String::from(&cookie.path).len()));
        let pairs: Vec<String> = found
            .iter()
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect();
        HeaderValue::from_bytes(pairs.join("; ").as_bytes())
            .ok()
            .filter(|value| !value.is_empty())
    }
}

fn public_suffix(domain: &str) -> bool {
    psl::suffix_str(domain) == Some(domain)
}

/// What JS asks of an open socket.
enum Order {
    Send(Message),
    Close(u16, String),
}

impl Shared {
    /// One socket from its handshake to its close: the peer's code and reason.
    async fn talk(
        &self,
        id: i64,
        url: &str,
        protocols: &[String],
        mut inbox: UnboundedReceiver<Order>,
    ) -> Result<(u16, String), String> {
        let (socket, protocol) = {
            let handshake = self.handshake(url, protocols);
            tokio::pin!(handshake);
            tokio::select! {
                open = &mut handshake => open?,
                // JS sends nothing before the handshake ends: this is a close.
                _ = inbox.recv() => return Err("closed before it was open".to_owned()),
            }
        };
        self.send(
            id,
            "socketOpen",
            json!({ "protocol": protocol, "extensions": "" }),
        );

        let (mut sink, mut stream) = socket.split();
        // Sending waits for the peer to read, which must not stop us reading.
        let write = async move {
            while let Some(order) = inbox.recv().await {
                match order {
                    Order::Send(message) => {
                        if sink.send(message).await.is_err() {
                            // Reading meets the same end, and says why.
                            break;
                        }
                    }
                    Order::Close(code, reason) => {
                        let frame = CloseFrame {
                            code: code.into(),
                            reason: reason.into(),
                        };
                        let _ = sink.send(Message::Close(Some(frame))).await;
                        sleep(CLOSING).await;
                        return Err("the server did not answer the close".to_owned());
                    }
                }
            }
            std::future::pending().await
        };
        let read = async {
            while let Some(message) = stream.next().await {
                match message.map_err(|e| reason(&e))? {
                    Message::Text(text) => {
                        self.send(id, "socketMessage", json!({ "text": text.as_str() }));
                    }
                    Message::Binary(bytes) => {
                        let bytes = BASE64_STANDARD.encode(bytes);
                        self.send(id, "socketMessage", json!({ "base64": bytes }));
                    }
                    Message::Close(frame) => {
                        // Reading on sends our answer; the server hangs up.
                        let _ = timeout(Duration::from_secs(1), stream.next()).await;
                        return Ok(frame.map_or((1005, String::new()), |frame| {
                            (frame.code.into(), frame.reason.to_string())
                        }));
                    }
                    _ => {}
                }
            }
            Err("the connection ended without a close".to_owned())
        };
        first(read, write).await
    }

    async fn handshake(
        &self,
        url: &str,
        protocols: &[String],
    ) -> Result<(WebSocketStream<reqwest::Upgraded>, String), String> {
        // `ws:` to `http:`, `wss:` to `https:`.
        let url = match url.get(..2) {
            Some(scheme) if scheme.eq_ignore_ascii_case("ws") => format!("http{}", &url[2..]),
            _ => url.to_owned(),
        };
        let url = Url::parse(&url).map_err(|e| format!("Invalid URL: {e}"))?;
        let key = generate_key();
        let mut request = self
            .upgrades
            .get(url.clone())
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(header::SEC_WEBSOCKET_KEY, &key);
        if !protocols.is_empty() {
            request = request.header(header::SEC_WEBSOCKET_PROTOCOL, protocols.join(", "));
        }
        self.recall().await;
        if let Some(cookies) = lock(&self.cookies).header(&url) {
            request = request.header(header::COOKIE, cookies);
        }
        let response = request.send().await.map_err(|e| reason(&e))?;
        self.take_cookies(&url, response.headers());
        if response.status() != StatusCode::SWITCHING_PROTOCOLS {
            return Err(format!("the server answered {}", response.status()));
        }
        let given = |name| {
            let value = response.headers().get(name);
            value
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        if given(header::SEC_WEBSOCKET_ACCEPT) != derive_accept_key(key.as_bytes()) {
            return Err("the server's handshake is wrong".to_owned());
        }
        let protocol = given(header::SEC_WEBSOCKET_PROTOCOL);
        if !protocol.is_empty() && !protocols.contains(&protocol) {
            return Err("the server chose a protocol it was not offered".to_owned());
        }
        if !given(header::SEC_WEBSOCKET_EXTENSIONS).is_empty() {
            return Err("the server chose an extension it was not offered".to_owned());
        }
        let connection = response.upgrade().await.map_err(|e| reason(&e))?;
        let socket = WebSocketStream::from_raw_socket(connection, Role::Client, None).await;
        Ok((socket, protocol))
    }
}

async fn first<T>(a: impl Future<Output = T>, b: impl Future<Output = T>) -> T {
    tokio::select! {
        out = a => out,
        out = b => out,
    }
}

#[cfg(test)]
mod tests;
