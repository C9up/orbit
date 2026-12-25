use std::io::BufRead;
use std::net::TcpListener;

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

use super::*;

const SEED: [u8; 32] = [7; 32];

fn signer(seed: [u8; 32]) -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&seed).unwrap()
}

fn app(url: &str) -> App {
    App {
        id: "com.example.app".to_owned(),
        version: "1.9.0".to_owned(),
        url: Url::parse(url).unwrap(),
        key: signer(SEED).public_key().as_ref().to_vec(),
    }
}

fn sum(bytes: &[u8]) -> String {
    let mut sum = Context::new(&SHA256);
    sum.update(bytes);
    hex(sum)
}

fn told(version: &str, bytes: &[u8]) -> Value {
    json!({
        "id": "com.example.app", "kind": "deb", "version": version, "notes": "Été",
        "file": "app.bin", "size": bytes.len(), "sha256": sum(bytes),
    })
}

fn signed(release: &Value, seed: [u8; 32]) -> Vec<u8> {
    let release = release.to_string();
    let signature = BASE64_STANDARD.encode(signer(seed).sign(release.as_bytes()));
    json!({ "release": release, "signature": signature })
        .to_string()
        .into_bytes()
}

/// Answer each path with its bytes, or 404.
fn serve(files: Vec<(String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/some/where", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut lines = io::BufReader::new(stream.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while !lines.next().unwrap().unwrap().is_empty() {}
            let path = first.split(' ').nth(1).unwrap();
            let found = files.iter().find(|(name, _)| name == path);
            let (status, body) = found.map_or(("404 Not Found", &[][..]), |(_, b)| ("200 OK", b));
            let head = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&[head.as_bytes(), body].concat());
        }
    });
    base
}

fn wait<T>(work: impl std::future::Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build().unwrap().block_on(work)
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("orbit-updates-{}-{name}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn orders_versions_by_number() {
    assert!(numbers("1.10.0") > numbers("1.9.9"));
    for wrong in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.-3"] {
        assert_eq!(numbers(wrong), None, "{wrong}");
    }
}

#[test]
fn trusts_a_manifest_of_the_app_s_own_only() {
    let app = app("https://example.com");
    let read = |release: &Value, seed| app.read(&signed(release, seed), "deb");
    let good = told("2.0.0", b"new");
    assert_eq!(read(&good, SEED).unwrap().notes, "Été");
    let refused = |answer: Result<Release, Failure>| answer.unwrap_err().code;
    assert_eq!(refused(read(&good, [8; 32])), "E_ORBIT_UPDATES_UNTRUSTED");
    let manifest = String::from_utf8(signed(&good, SEED)).unwrap();
    let changed = manifest.replace("2.0.0", "3.0.0");
    assert_eq!(
        refused(app.read(changed.as_bytes(), "deb")),
        "E_ORBIT_UPDATES_UNTRUSTED"
    );
    assert_eq!(refused(app.read(b"{}", "deb")), "E_ORBIT_UPDATES_UNTRUSTED");
    for (name, value) in [("id", "com.example.other"), ("kind", "windows")] {
        let mut other = good.clone();
        other[name] = value.into();
        assert_eq!(refused(read(&other, SEED)), "E_ORBIT_UPDATES_UNTRUSTED");
    }
    for (name, value) in [
        ("file", json!("../app")),
        ("version", json!("2")),
        ("size", json!(0)),
    ] {
        let mut other = good.clone();
        other[name] = value;
        assert_eq!(refused(read(&other, SEED)), "E_ORBIT_UPDATES_FAILED");
    }
}

#[test]
fn finds_a_newer_version_and_never_an_older_one() {
    let manifest = format!("/some/where/deb-{}.json", std::env::consts::ARCH);
    let check = |version: &str| {
        let files = vec![(manifest.clone(), signed(&told(version, b"new"), SEED))];
        wait(app(&serve(files)).check("deb")).unwrap()
    };
    assert_eq!(check("1.10.0").unwrap().version, "1.10.0");
    assert_eq!(check("1.9.0"), None);
    assert_eq!(check("1.8.9"), None);
    let failure = wait(app(&serve(Vec::new())).check("deb")).unwrap_err();
    assert!(failure.message.contains("404"), "{failure}");
}

#[test]
fn keeps_only_the_file_that_was_signed() {
    let new = vec![5; 300_000];
    let release = app("https://example.com")
        .read(&signed(&told("2.0.0", &new), SEED), "deb")
        .unwrap();
    let to = folder("download").join("app.bin");
    let fetch = |bytes: Vec<u8>| {
        let app = app(&serve(vec![("/some/where/app.bin".to_owned(), bytes)]));
        let mut last = 0;
        let url = app.at("app.bin").unwrap();
        wait(download(url, &release, &to, |received| last = received)).map(|()| last)
    };
    assert_eq!(fetch(new.clone()), Ok(300_000));
    let mut changed = new.clone();
    changed[9] = 6;
    for wrong in [changed, new[1..].to_vec(), [new.clone(), vec![5]].concat()] {
        assert_eq!(fetch(wrong).unwrap_err().code, "E_ORBIT_UPDATES_UNTRUSTED");
    }
    fs::remove_dir_all(to.parent().unwrap()).unwrap();
}

#[test]
fn asks_over_tls_but_for_this_machine() {
    let safe = |url| is_safe(&Url::parse(url).unwrap());
    assert!(safe("https://example.com/") && safe("http://127.0.0.1:8/"));
    assert!(!safe("http://example.com/") && !safe("file:///etc/passwd"));
}

#[test]
fn replaces_a_whole_file_or_none() {
    let folder = folder("replace");
    let (image, file) = (folder.join("app"), folder.join("next"));
    fs::write(&image, "old").unwrap();
    fs::write(&file, "new").unwrap();
    assert!(replace(&image, &file, &sum(b"other")).is_err());
    assert_eq!(fs::read(&image).unwrap(), b"old");
    replace(&image, &file, &sum(b"new")).unwrap();
    assert_eq!(fs::read(&image).unwrap(), b"new");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn is_in_an_appimage_only_from_its_folder() {
    let folder = folder("place").canonicalize().unwrap();
    let image = folder.join("app.AppImage");
    fs::write(&image, "").unwrap();
    let place = |program: &str| {
        Place::on_linux(
            Path::new(program),
            Some(image.clone()),
            Some(folder.clone()),
        )
    };
    let inside = folder.join("usr").join("bin").join("app");
    let ours = place(&inside.to_string_lossy());
    assert_eq!(ours, Place::AppImage(image.clone()));
    assert!(ours.installs());
    assert_eq!(place("/usr/bin/app"), Place::Other("deb"));
    assert!(!Place::Other("deb").installs());
    fs::remove_dir_all(folder).unwrap();
}
