//! What tests/web/conformance.ts cannot see from JS: OrbitWebModuleTest.kt's
//! cases for redirects, credentials, cookies and malformed requests.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver};

use super::*;

/// One connection per request, answered with what `route` gives for its head
/// (the request line and headers) and its body.
fn serve(route: impl Fn(&str, &str) -> String + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let route = Arc::new(route);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let route = route.clone();
            std::thread::spawn(move || {
                let _ = answer(stream, &*route);
            });
        }
    });
    base
}

fn answer(mut stream: TcpStream, route: &dyn Fn(&str, &str) -> String) -> std::io::Result<()> {
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte)?;
        request.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&request).to_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    let reply = route(
        &String::from_utf8_lossy(&request),
        &String::from_utf8_lossy(&body),
    );
    stream.write_all(reply.as_bytes())
}

fn ok(body: &str) -> String {
    let length = body.len();
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n{body}")
}

fn moved(status: u16, to: &str) -> String {
    format!("HTTP/1.1 {status} Moved\r\nConnection: close\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n")
}

struct App {
    web: Web,
    events: Receiver<(String, Value)>,
}

impl App {
    fn new() -> App {
        let (sender, events) = channel();
        let emit = move |event: &str, payload| {
            let _ = sender.send((event.to_owned(), payload));
        };
        App {
            web: Web::new(Box::new(emit)).unwrap(),
            events,
        }
    }

    fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        let methods = self.web.methods();
        let index = methods.iter().position(|name| *name == method).unwrap();
        self.web.call(index, args.as_array().unwrap())
    }

    /// The events of one request, by name; the last one wins.
    fn fetch(&self, url: &str, extra: Value) -> HashMap<String, Value> {
        let mut spec = json!({
            "method": "GET", "url": url, "headers": [], "mode": "whole",
            "timeout": 0, "credentials": true, "redirect": "follow",
        });
        for (key, value) in extra.as_object().unwrap() {
            spec[key] = value.clone();
        }
        self.call("request", json!([1, spec])).unwrap();
        let mut seen = HashMap::new();
        loop {
            let (event, payload) = self.events.recv_timeout(Duration::from_secs(5)).unwrap();
            let last = event == "httpComplete" || event == "httpError";
            seen.insert(event, payload);
            if last {
                return seen;
            }
        }
    }

    fn text(&self, url: &str, extra: Value) -> String {
        let seen = self.fetch(url, extra);
        let text = seen["httpComplete"]["text"].as_str();
        text.unwrap_or_else(|| panic!("{seen:?}")).to_owned()
    }
}

fn echo(head: &str, body: &str) -> String {
    ok(&format!("{head}{body}"))
}

#[test]
fn follows_redirects_as_a_browser_does() {
    let base = serve(|head, body| match head.split(' ').nth(1).unwrap() {
        "/redirect" => moved(302, "/echo?from=302"),
        "/see-other" => moved(303, "/echo?from=303"),
        "/keep" => moved(307, "/echo?from=307"),
        "/loop" => moved(302, "/loop"),
        "/file" => moved(302, "file:///etc/passwd"),
        _ => echo(head, body),
    });
    let app = App::new();
    let send = |method: &str| json!({ "method": method, "body": { "text": "sent" }, "headers": [["content-type", "a/b"]] });

    let seen = app.fetch(&format!("{base}/redirect"), send("POST"));
    assert_eq!(seen["httpResponse"]["redirected"], true);
    assert_eq!(seen["httpResponse"]["url"], format!("{base}/echo?from=302"));
    let text = seen["httpComplete"]["text"].as_str().unwrap();
    assert!(text.starts_with("GET /echo?from=302 "), "{text}");
    assert!(!text.contains("sent") && !text.contains("a/b"), "{text}");

    let kept = app.text(&format!("{base}/keep"), send("POST"));
    assert!(
        kept.starts_with("POST ") && kept.ends_with("sent"),
        "{kept}"
    );
    let other = app.text(&format!("{base}/see-other"), send("PUT"));
    assert!(other.starts_with("GET /echo?from=303 "), "{other}");

    for (path, redirect) in [
        ("redirect", "error"),
        ("loop", "follow"),
        ("file", "follow"),
    ] {
        let seen = app.fetch(&format!("{base}/{path}"), json!({ "redirect": redirect }));
        assert_eq!(seen["httpError"]["message"], "redirect", "{path}");
    }
    let manual = app.fetch(&format!("{base}/redirect"), json!({ "redirect": "manual" }));
    assert_eq!(manual["httpResponse"]["status"], 302);
}

#[test]
fn leaves_credentials_behind_on_a_redirect_to_another_origin() {
    // Here, to the other origin, and back: once dropped, they stay dropped.
    let home = Arc::new(Mutex::new(String::new()));
    let back = home.clone();
    let other = serve(move |_, _| moved(302, &format!("{}/echo", lock(&back))));
    let base = serve(move |head, body| match head.split(' ').nth(1).unwrap() {
        "/away" => moved(302, &other),
        "/here" => moved(302, "/echo"),
        _ => echo(head, body),
    });
    *lock(&home) = base.clone();
    let app = App::new();
    let mut headers: Vec<Value> = CREDENTIALS.map(|name| json!([name, "s3cret"])).into();
    headers.push(json!(["accept", "text/plain"]));
    let extra = json!({ "headers": headers, "credentials": false });

    let away = app.text(&format!("{base}/away"), extra.clone());
    assert!(!away.contains("s3cret"), "{away}");
    assert!(away.contains("accept: text/plain"), "{away}");
    let here = app.text(&format!("{base}/here"), extra);
    assert_eq!(here.matches("s3cret").count(), CREDENTIALS.len(), "{here}");
}

#[test]
fn refuses_a_method_or_a_header_that_would_add_lines() {
    let app = App::new();
    let refused = |extra: Value| {
        let seen = app.fetch("http://127.0.0.1:1/", extra);
        seen["httpError"]["message"].as_str().unwrap().to_owned()
    };
    let method = "GET / HTTP/1.1\r\nHost: evil\r\nX: y";
    assert_eq!(refused(json!({ "method": method })), "Invalid HTTP method");
    assert_eq!(refused(json!({ "method": "TRACE" })), "Invalid HTTP method");
    let header = |name: &str, value: &str| refused(json!({ "headers": [[name, value]] }));
    let invalid = "Invalid value for header 'X-A'";
    assert_eq!(header("X-A", "Bearer s3cret\r\nInjected: 1"), invalid);
    assert_eq!(header("X-A", "a\0b"), invalid);
    assert_eq!(header("X-A\r\nInjected", "1"), "Invalid header name");
}

#[test]
fn escapes_what_would_break_out_of_a_form_part() {
    let parts = [
        json!({ "name": "a\"\r\nX: 1", "value": "v" }),
        json!({ "name": "f", "filename": "b\".txt", "type": "text/plain\r\nX: 1", "base64": "AQ==" }),
    ];
    let (_, bytes) = form(&parts).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(
        text.contains("name=\"a%22%0D%0AX: 1\"\r\n\r\nv\r\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "filename=\"b%22.txt\"\r\nContent-Type: application/octet-stream\r\n\r\n\u{1}\r\n"
        ),
        "{text}"
    );
}

#[test]
fn times_out_and_aborts() {
    let base = serve(|head, body| {
        if head.starts_with("GET /slow") {
            std::thread::sleep(Duration::from_millis(600));
        }
        echo(head, body)
    });
    let app = App::new();
    let slow = format!("{base}/slow");
    assert_eq!(
        app.fetch(&slow, json!({ "timeout": 100 }))["httpError"]["timeout"],
        true
    );

    let spec = json!({ "url": slow, "mode": "whole" });
    app.call("request", json!([2, spec])).unwrap();
    app.call("abort", json!([2])).unwrap();
    assert!(app.events.recv_timeout(Duration::from_millis(900)).is_err());

    let refused = app.fetch("http://127.0.0.1:1/", json!({}));
    assert_eq!(refused["httpError"]["timeout"], false);
}

/// `jar` hears `set` from `from`; the `Cookie` header it then gives `to`.
fn cookies(jar: &mut Jar, from: &str, set: &[&str], to: &str) -> Option<String> {
    let mut headers = HeaderMap::new();
    for cookie in set {
        headers.append(header::SET_COOKIE, cookie.parse().unwrap());
    }
    jar.take(&Url::parse(from).unwrap(), &headers);
    let sent = jar.header(&Url::parse(to).unwrap())?;
    Some(sent.to_str().unwrap().to_owned())
}

#[test]
fn keeps_cookies_to_the_hosts_rfc_6265_allows() {
    let jar = &mut Jar::default();
    let good = "http://good.example/echo";
    // Another domain's cookie, and a public suffix's: refused.
    let evil = [
        "session=attacker; Domain=good.example",
        "wide=1; Domain=example",
    ];
    assert_eq!(cookies(jar, "http://evil.example/", &evil, good), None);
    // Without a Domain, to that exact host only.
    let session = ["session=s3cret; HttpOnly"];
    assert_eq!(
        cookies(jar, good, &session, good).unwrap(),
        "session=s3cret"
    );
    assert_eq!(cookies(jar, good, &[], "http://notgood.example/"), None);
    assert_eq!(cookies(jar, good, &[], "http://sub.good.example/"), None);
    // With one, to the domain and its subdomains, not to look-alikes.
    let shared = ["shared=1; Domain=good.example; Path=/"];
    let sub = "http://sub.good.example/echo";
    assert_eq!(
        cookies(jar, "http://www.good.example/", &shared, sub).unwrap(),
        "shared=1"
    );
    assert_eq!(cookies(jar, good, &[], "http://notgood.example/"), None);
    // Longer paths first.
    let deep = ["deep=1; Path=/echo"];
    let all = "deep=1; session=s3cret; shared=1";
    assert_eq!(cookies(jar, good, &deep, good).unwrap(), all);
    // Max-Age=0 removes.
    let gone = ["session=; Max-Age=0"];
    assert_eq!(cookies(jar, good, &gone, good).unwrap(), "deep=1; shared=1");
    // Secure, over TLS only.
    let secure = ["safe=1; Secure"];
    assert_eq!(
        cookies(jar, "https://tls.example/", &secure, "http://tls.example/"),
        None
    );
}

#[test]
fn keeps_a_public_suffix_cookie_to_the_host_that_set_it() {
    let jar = &mut Jar::default();
    let set = ["test=marker; Domain=co.uk; Path=/"];
    assert_eq!(
        cookies(jar, "http://co.uk/", &set, "http://shop.co.uk/"),
        None
    );
    assert_eq!(
        cookies(jar, "http://co.uk/", &[], "http://co.uk/").unwrap(),
        "test=marker"
    );
}

#[test]
fn holds_a_character_cut_between_two_chunks() {
    let mut bytes = "a😀".as_bytes()[..3].to_vec();
    assert_eq!(take_text(&mut bytes, false), "a");
    bytes.extend_from_slice(&"😀b".as_bytes()[2..]);
    assert_eq!(take_text(&mut bytes, false), "😀b");
    // Bytes that no other could complete are replaced at once.
    bytes.extend_from_slice(b"\xff\xc3");
    assert_eq!(take_text(&mut bytes, false), "\u{fffd}");
    assert_eq!(take_text(&mut bytes, true), "\u{fffd}");
    assert!(bytes.is_empty());
}

#[test]
fn gives_random_bytes_within_the_api_s_limit() {
    let app = App::new();
    let first = app.call("randomBytes", json!([32])).unwrap();
    assert_eq!(decode64(&first).unwrap().len(), 32);
    assert_ne!(first, app.call("randomBytes", json!([32])).unwrap());
    assert!(app.call("randomBytes", json!([65537])).is_err());
    assert!(app.call("randomBytes", json!([-1])).is_err());
}

#[test]
fn refuses_a_socket_whose_handshake_is_wrong() {
    let base = serve(|_, _| {
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: no\r\n\r\n".to_owned()
    });
    let app = App::new();
    let url = base.replace("http:", "ws:");
    app.call("socketOpen", json!([3, url, []])).unwrap();
    let next = || app.events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(next().0, "socketError");
    let (event, payload) = next();
    assert_eq!(
        (event.as_str(), &payload["code"]),
        ("socketClose", &json!(1006))
    );
}

#[test]
fn recalls_the_cookies_that_last_as_they_were() {
    let jar = &mut Jar::default();
    let good = "https://good.example/";
    let set = [
        "session=1; Path=/",
        "token=2; Max-Age=600; Path=/; Secure",
        "wide=3; Max-Age=600; Path=/; Domain=good.example",
    ];
    let empty = jar.lasting();
    cookies(jar, good, &set[..1], good);
    assert_eq!(jar.lasting(), empty);
    cookies(jar, good, &set, good);
    let kept = jar.lasting();

    let again = &mut Jar::default();
    again.recall(&kept);
    assert_eq!(again.lasting(), kept);
    assert_eq!(cookies(again, good, &[], good).unwrap(), "token=2; wide=3");
    let sub = "https://sub.good.example/";
    assert_eq!(cookies(again, good, &[], sub).unwrap(), "wide=3");
    let plain = "http://good.example/";
    assert_eq!(cookies(again, good, &[], plain).unwrap(), "wide=3");
    // The server takes one back: it is gone from what is kept too.
    cookies(again, good, &["token=; Max-Age=0; Path=/; Secure"], good);
    assert_ne!(again.lasting(), kept);
    again.recall(b"not json");
    assert_eq!(cookies(again, good, &[], good).unwrap(), "wide=3");
}
