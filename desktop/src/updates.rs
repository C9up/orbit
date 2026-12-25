//! `OrbitUpdates`: the app's newer versions (js/updates.ts), found where its
//! `desktop.json` says and signed with its key. The key's public half is built
//! in, so whoever holds the server cannot make the app install anything.
//!
//! What was downloaded is installed once the app has closed (`install`): an
//! AppImage is replaced, Windows' installer runs silently. A .deb is the
//! system's to replace, and a Mac's app is dragged by hand: for those the app
//! can only open the download.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use aws_lc_rs::digest::{Context, SHA256};
use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};
use base64::prelude::{Engine, BASE64_STANDARD};
use reqwest::{redirect, Client, Response, Url};
use serde_json::{json, Value};

use crate::folders;
use crate::modules::{no_method, Answer, Emit, Failure, Module, Settle};
use crate::web::reason;
use crate::window::{post, Post};

const URL: Option<&str> = option_env!("ORBIT_APP_UPDATES");
const KEY: Option<&str> = option_env!("ORBIT_APP_UPDATES_KEY");
const VERSION: Option<&str> = option_env!("ORBIT_APP_VERSION");

const MAX_MANIFEST: usize = 256 << 10;
const MAX_FILE: u64 = 2 << 30;

/// What was downloaded and is there to install. For the whole process: it
/// outlives the module, and the window.
static READY: Mutex<Option<Ready>> = Mutex::new(None);

struct Ready {
    file: PathBuf,
    release: Release,
    place: Place,
    reopen: bool,
}

/// How this copy of the app came here.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    AppImage(PathBuf),
    /// By its installer, which left an uninstaller beside the program.
    Windows,
    /// By other means, which replace it too: the kind of file they take.
    Other(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Release {
    version: String,
    notes: String,
    /// Beside the manifest.
    file: String,
    size: u64,
    sha256: String,
}

/// The app these updates are of.
struct App {
    id: String,
    version: String,
    url: Url,
    key: Vec<u8>,
}

pub struct Updates {
    emit: Arc<Emit>,
    /// What `check` last found.
    found: Arc<Mutex<Option<Release>>>,
    busy: Arc<Mutex<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(why: impl std::fmt::Display) -> Failure {
    Failure::new("E_ORBIT_UPDATES_FAILED", why.to_string())
}

fn untrusted(why: &str) -> Failure {
    Failure::new("E_ORBIT_UPDATES_UNTRUSTED", why)
}

/// `1.2.3` as numbers, which order as versions do.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// The network's own machine is the only one to be trusted without TLS.
fn is_safe(url: &Url) -> bool {
    url.scheme() == "https"
        || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
}

impl App {
    fn built_in() -> Result<App, Failure> {
        let read = || {
            let url = Url::parse(URL?).ok().filter(is_safe)?;
            Some(App {
                id: folders::id()?.to_owned(),
                version: VERSION?.to_owned(),
                url,
                key: BASE64_STANDARD.decode(KEY?).ok()?,
            })
        };
        // Another app's bytecode is not the app these are built in for.
        let own = folders::id().is_some() && folders::id() == crate::APP_ID;
        read().filter(|_| own).ok_or_else(|| {
            Failure::new(
                "E_ORBIT_UPDATES_OFF",
                "the app was not packaged with “updates” and “updatesKey” in its desktop.json",
            )
        })
    }

    /// The release a manifest tells of, once it is known to be the app's own.
    fn read(&self, manifest: &[u8], kind: &str) -> Result<Release, Failure> {
        let manifest: Value =
            serde_json::from_slice(manifest).map_err(|_| failed("the manifest is not JSON"))?;
        let said = manifest["release"].as_str().unwrap_or("");
        let signature = BASE64_STANDARD
            .decode(manifest["signature"].as_str().unwrap_or(""))
            .unwrap_or_default();
        UnparsedPublicKey::new(&ED25519, &self.key)
            .verify(said.as_bytes(), &signature)
            .map_err(|_| untrusted("the manifest is not signed with the app's key"))?;
        let said: Value = serde_json::from_str(said).map_err(failed)?;
        let text = |name: &str| said[name].as_str().unwrap_or("").to_owned();
        // One key may sign several apps, and each app's files.
        if text("id") != self.id || text("kind") != kind {
            return Err(untrusted("the manifest is another app's"));
        }
        let release = Release {
            version: text("version"),
            notes: text("notes"),
            file: text("file"),
            size: said["size"].as_u64().unwrap_or(0),
            sha256: text("sha256"),
        };
        let sound = numbers(&release.version).is_some()
            && folders::is_name(&release.file)
            && release.sha256.len() == 64
            && (1..=MAX_FILE).contains(&release.size);
        sound
            .then_some(release)
            .ok_or_else(|| failed("the manifest lacks something"))
    }

    fn is_newer(&self, release: &Release) -> bool {
        numbers(&release.version) > numbers(&self.version)
    }

    async fn check(&self, kind: &str) -> Result<Option<Release>, Failure> {
        let name = format!("{kind}-{}.json", std::env::consts::ARCH);
        let mut answer = get(self.at(&name)?).await?;
        let mut manifest = Vec::new();
        while let Some(chunk) = answer.chunk().await.map_err(|e| failed(reason(&e)))? {
            manifest.extend_from_slice(&chunk);
            if manifest.len() > MAX_MANIFEST {
                return Err(failed("the manifest is too large"));
            }
        }
        let release = self.read(&manifest, kind)?;
        Ok(Some(release).filter(|release| self.is_newer(release)))
    }

    /// A file's address: `is_name` keeps it beside the others.
    fn at(&self, file: &str) -> Result<Url, Failure> {
        let mut url = self.url.clone();
        url.path_segments_mut()
            .map_err(|()| failed("the updates' address takes no file"))?
            .pop_if_empty()
            .push(file);
        Ok(url)
    }
}

async fn get(url: Url) -> Result<Response, Failure> {
    let safely = redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 || !is_safe(attempt.url()) {
            attempt.error("a redirect that is not followed")
        } else {
            attempt.follow()
        }
    });
    let client = Client::builder()
        .redirect(safely)
        .connect_timeout(Duration::from_secs(30))
        // Between two pieces, however long the whole takes.
        .read_timeout(Duration::from_secs(60))
        .user_agent("orbit")
        .build()
        .map_err(|e| failed(reason(&e)))?;
    let answer = client.get(url).send().await;
    let answer = answer.map_err(|e| failed(reason(&e)))?;
    if !answer.status().is_success() {
        return Err(failed(format!("the server answered {}", answer.status())));
    }
    Ok(answer)
}

/// Write the release's file at `to`, and check it is the one signed.
async fn download(
    url: Url,
    release: &Release,
    to: &Path,
    mut tell: impl FnMut(u64),
) -> Result<(), Failure> {
    let mut answer = get(url).await?;
    let mut file = File::create(to).map_err(failed)?;
    let mut sum = Context::new(&SHA256);
    let mut received = 0;
    while let Some(chunk) = answer.chunk().await.map_err(|e| failed(reason(&e)))? {
        received += chunk.len() as u64;
        if received > release.size {
            break;
        }
        sum.update(&chunk);
        file.write_all(&chunk).map_err(failed)?;
        tell(received);
    }
    if received != release.size || hex(sum) != release.sha256 {
        return Err(untrusted("the file is not the one that was signed"));
    }
    file.sync_all().map_err(failed)
}

fn hex(sum: Context) -> String {
    let bytes = sum.finish();
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Copy a file if it still is the one signed.
fn copy_checked(from: &Path, to: &mut impl Write, sha256: &str) -> io::Result<()> {
    let mut from = File::open(from)?;
    let mut sum = Context::new(&SHA256);
    let mut piece = vec![0; 1 << 16];
    loop {
        let read = from.read(&mut piece)?;
        if read == 0 {
            break;
        }
        sum.update(&piece[..read]);
        to.write_all(&piece[..read])?;
    }
    if hex(sum) == sha256 {
        Ok(())
    } else {
        Err(io::Error::other("the downloaded file changed"))
    }
}

impl Place {
    fn here() -> Place {
        let program = std::env::current_exe().unwrap_or_default();
        let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
        if cfg!(windows) {
            return match program.with_file_name("uninstall.exe").is_file() {
                true => Place::Windows,
                false => Place::Other("windows"),
            };
        }
        if cfg!(target_os = "macos") {
            return Place::Other("mac");
        }
        Place::on_linux(&program, named("APPIMAGE"), named("APPDIR"))
    }

    /// What an AppImage sets, the programs it starts inherit: this one is in
    /// it only if it runs from its folder.
    fn on_linux(program: &Path, image: Option<PathBuf>, inside: Option<PathBuf>) -> Place {
        let inside = inside.and_then(|folder| folder.canonicalize().ok());
        let ours = inside.is_some_and(|folder| program.starts_with(folder));
        match image.and_then(|image| image.canonicalize().ok()) {
            Some(image) if ours => Place::AppImage(image),
            _ => Place::Other("deb"),
        }
    }

    const fn kind(&self) -> &'static str {
        match self {
            Place::AppImage(_) => "appimage",
            Place::Windows => "windows",
            Place::Other(kind) => kind,
        }
    }

    /// Whether the app may replace itself.
    fn installs(&self) -> bool {
        match self {
            Place::AppImage(image) => {
                let next = beside(image);
                let made = File::create(&next).is_ok();
                let _ = fs::remove_file(next);
                made
            }
            Place::Windows => true,
            Place::Other(_) => false,
        }
    }
}

/// Where the next AppImage is written before it takes the other's place.
fn beside(image: &Path) -> PathBuf {
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    image.with_file_name(format!(".{name}.{}.new", std::process::id()))
}

impl Updates {
    pub fn new(emit: Emit) -> Updates {
        Updates {
            emit: Arc::new(emit),
            found: Arc::default(),
            busy: Arc::default(),
        }
    }
}

const METHODS: [&str; 3] = ["check", "download", "open"];

impl Module for Updates {
    fn methods(&self) -> &'static [&'static str] {
        &["version", "restart"]
    }

    fn call(&self, method: usize, _: &[Value]) -> Result<Value, String> {
        if method == 0 {
            return Ok(json!(VERSION.filter(|_| folders::id() == crate::APP_ID)));
        }
        match &mut *lock(&READY) {
            Some(ready) => ready.reopen = true,
            None => return Err("no update was downloaded".to_owned()),
        }
        post(Post::Quit(0));
        Ok(Value::Null)
    }

    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    /// Not on a `Worker`: closing the app does not wait for the network.
    fn start(&self, method: usize, _: Vec<Value>, settle: Settle) {
        let method = METHODS.get(method).copied().unwrap_or("");
        let (emit, found, busy) = (self.emit.clone(), self.found.clone(), self.busy.clone());
        let work = move || {
            // One after the other: both write the same file.
            let _one = lock(&busy);
            settle(run(method, &found, &**emit));
        };
        // Without a thread to spare, the promise is dropped with `settle`.
        let _ = std::thread::Builder::new()
            .name("orbit-updates".to_owned())
            .spawn(work);
    }
}

fn run(method: &str, found: &Mutex<Option<Release>>, emit: &dyn Fn(&str, Value)) -> Answer {
    let app = App::built_in()?;
    let place = Place::here();
    let waiting = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(failed)?;
    if method == "check" {
        let release = waiting.block_on(app.check(place.kind()))?;
        let told = release.as_ref().map(|release| {
            json!({
                "version": release.version,
                "notes": release.notes,
                "size": release.size,
                "installs": place.installs(),
            })
        });
        *lock(found) = release;
        return Ok(told.into());
    }
    let release = lock(found).clone();
    let release = release.ok_or_else(|| failed("no newer version was found"))?;
    let url = app.at(&release.file)?;
    match method {
        "open" => browse(&url).map(|()| Value::Null).map_err(failed),
        "download" if !place.installs() => Err(Failure::new(
            "E_ORBIT_UPDATES_MANUAL",
            "this copy of the app cannot replace itself",
        )),
        "download" => {
            if matches!(&*lock(&READY), Some(ready) if ready.release == release) {
                return Ok(Value::Null);
            }
            let folder = folders::cache("updates")?;
            // Installed already, or never.
            let _ = fs::remove_dir_all(&folder);
            folders::make(&folder).map_err(failed)?;
            let file = folder.join(&release.file);
            let mut shown = 0;
            let tell = |received: u64| {
                let percent = received * 100 / release.size;
                if percent > shown {
                    shown = percent;
                    emit("progress", json!([received, release.size]));
                }
            };
            waiting.block_on(download(url, &release, &file, tell))?;
            *lock(&READY) = Some(Ready {
                file,
                release,
                place,
                reopen: false,
            });
            Ok(Value::Null)
        }
        _ => Err(no_method()),
    }
}

/// Open the download in the user's browser.
fn browse(url: &Url) -> io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut opened = Command::new(program).arg(url.as_str()).spawn()?;
    std::thread::spawn(move || opened.wait());
    Ok(())
}

/// The app has closed: put what it downloaded in its place, and open it again
/// if it asked to. What fails leaves the version that was there.
pub fn install() {
    let Some(ready) = lock(&READY).take() else {
        return;
    };
    if let Err(why) = ready.install() {
        eprintln!("the update was not installed: {why}");
        if ready.reopen {
            let _ = std::env::current_exe().and_then(|program| open(&program));
        }
    }
}

impl Ready {
    fn install(&self) -> io::Result<()> {
        let sha256 = &self.release.sha256;
        match &self.place {
            Place::AppImage(image) => {
                replace(image, &self.file, sha256)?;
                let _ = fs::remove_file(&self.file);
                // From here on the new one is there: only opening it can fail.
                if self.reopen {
                    let _ = open(image).inspect_err(|why| eprintln!("{}: {why}", image.display()));
                }
                Ok(())
            }
            // It waits for this process to end, and opens the app itself.
            Place::Windows => {
                copy_checked(&self.file, &mut io::sink(), sha256)?;
                let mut installer = Command::new(&self.file);
                installer.args(["/S", "/UPDATE"]);
                if self.reopen {
                    installer.arg("/REOPEN");
                }
                apart(&mut installer).spawn().map(drop)
            }
            Place::Other(_) => Err(io::ErrorKind::Unsupported.into()),
        }
    }
}

/// Put `file` where `image` is, at once: the name always has a whole one.
fn replace(image: &Path, file: &Path, sha256: &str) -> io::Result<()> {
    let next = beside(image);
    let written = File::create(&next)
        .and_then(|mut to| copy_checked(file, &mut to, sha256).and_then(|()| to.sync_all()))
        .and_then(|()| fs::set_permissions(&next, fs::metadata(image)?.permissions()))
        .and_then(|()| fs::rename(&next, image));
    if written.is_err() {
        let _ = fs::remove_file(next);
    }
    written
}

/// Start the app anew, as if from the desktop.
fn open(program: &Path) -> io::Result<()> {
    let mut app = Command::new(program);
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        app.env_remove(name);
    }
    apart(&mut app).spawn().map(drop)
}

/// Not held back by, nor stopped with, the terminal this one runs in.
fn apart(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

#[cfg(test)]
mod tests;
