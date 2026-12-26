//! Linux: the desktop's own service, over D-Bus.
//! <https://specifications.freedesktop.org/notification/latest/>

use std::collections::HashMap;

use futures_util::StreamExt;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zbus::zvariant::Value;

use super::{failed, icon, Asked, Tell, Told};
use crate::modules::{Failure, Settle};

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Service {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;
    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;
    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

/// What a click on the notification itself is called.
const ITSELF: &str = "default";

enum Order {
    Show(Asked, Settle),
    Close(String),
}

pub struct System(UnboundedSender<Order>);

impl System {
    pub fn new(tell: Tell) -> Result<System, String> {
        System::on(None, tell)
    }

    /// On this bus, or on the user's.
    fn on(bus: Option<String>, tell: Tell) -> Result<System, String> {
        let (orders, asked) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("orbit-notify".to_owned())
            .spawn(move || runtime.block_on(serve(bus, asked, tell)))
            .map_err(|e| e.to_string())?;
        Ok(System(orders))
    }

    pub fn show(&self, asked: Asked, settle: Settle) {
        if let Err(back) = self.0.send(Order::Show(asked, settle)) {
            if let Order::Show(_, settle) = back.0 {
                settle(Err(failed("its thread stopped")));
            }
        }
    }

    pub fn close(&self, key: String) {
        let _ = self.0.send(Order::Close(key));
    }
}

/// They stay: a click opens the app, by its entry.
pub const fn leave() {}

/// As a service that reads markup shows it as it is.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

struct Desk {
    service: ServiceProxy<'static>,
    clicks: ActionInvokedStream,
    ends: NotificationClosedStream,
    markup: bool,
    icon: String,
    /// Those on screen, by their key: the service's number, and the app's.
    shown: HashMap<String, (u32, i64)>,
}

impl Desk {
    async fn open(bus: Option<&str>) -> zbus::Result<Desk> {
        let bus = match bus {
            Some(address) => zbus::connection::Builder::address(address)?.build().await?,
            None => zbus::Connection::session().await?,
        };
        let service = ServiceProxy::new(&bus).await?;
        let clicks = service.receive_action_invoked().await?;
        let ends = service.receive_notification_closed().await?;
        // The first call: it fails when the desktop has no such service.
        let can = service.get_capabilities().await?;
        let icon = icon().map(|file| file.to_string_lossy().into_owned());
        Ok(Desk {
            service,
            clicks,
            ends,
            markup: can.iter().any(|one| one == "body-markup"),
            icon: icon.unwrap_or_default(),
            shown: HashMap::new(),
        })
    }

    async fn show(&mut self, asked: &Asked) -> zbus::Result<()> {
        let body = if self.markup {
            plain(&asked.body)
        } else {
            asked.body.clone()
        };
        let mut actions = vec![ITSELF, ""];
        // The app's names are its own: one may be the word above.
        let names: Vec<_> = (0..asked.actions.len()).map(|at| at.to_string()).collect();
        for (name, (_, label)) in names.iter().zip(&asked.actions) {
            actions.extend([name.as_str(), label.as_str()]);
        }
        let mut hints = HashMap::new();
        if let Some(id) = crate::folders::id() {
            hints.insert("desktop-entry", Value::from(id));
        }
        if asked.silent {
            hints.insert("suppress-sound", Value::from(true));
        }
        let replaced = self.shown.get(&asked.key).map_or(0, |(number, _)| *number);
        let name = crate::APP_NAME.unwrap_or("");
        let number = self
            .service
            .notify(
                name,
                replaced,
                &self.icon,
                &asked.title,
                &body,
                &actions,
                hints,
                -1,
            )
            .await?;
        self.shown.insert(asked.key.clone(), (number, asked.id));
        Ok(())
    }

    fn key_of(&self, number: u32) -> Option<String> {
        let mut shown = self.shown.iter();
        let found = shown.find(|(_, (one, _))| *one == number);
        found.map(|(key, _)| key.clone())
    }
}

fn unavailable(why: &zbus::Error) -> Failure {
    Failure::new(
        "E_ORBIT_NOTIFICATIONS_UNAVAILABLE",
        format!("this desktop shows no notifications: {why}"),
    )
}

async fn serve(bus: Option<String>, mut asked: UnboundedReceiver<Order>, tell: Tell) {
    let mut desk: Option<Desk> = None;
    // The buttons of each, by the app's number.
    let mut buttons: HashMap<i64, Vec<String>> = HashMap::new();
    loop {
        let order = match &mut desk {
            None => asked.recv().await,
            Some(at) => tokio::select! {
                order = asked.recv() => order,
                Some(click) = at.clicks.next() => {
                    if let Ok(click) = click.args() {
                        let key = at.key_of(click.id);
                        if let Some((_, id)) = key.and_then(|key| at.shown.get(&key)) {
                            let button = click.action_key.parse::<usize>().ok();
                            let names = buttons.get(id);
                            let chosen = button.and_then(|at| names?.get(at).cloned());
                            tell(*id, chosen.map_or(Told::Clicked, Told::Chose));
                        }
                    }
                    continue;
                }
                Some(end) = at.ends.next() => {
                    if let Ok(end) = end.args() {
                        if let Some((_, id)) = at.key_of(end.id).and_then(|key| at.shown.remove(&key)) {
                            buttons.remove(&id);
                            tell(id, Told::Closed);
                        }
                    }
                    continue;
                }
            },
        };
        match order {
            None => return,
            Some(Order::Close(key)) => {
                if let Some(at) = &mut desk {
                    if let Some((number, id)) = at.shown.remove(&key) {
                        buttons.remove(&id);
                        let _ = at.service.close_notification(number).await;
                    }
                }
            }
            Some(Order::Show(asked, settle)) => {
                if desk.is_none() {
                    // Asked again each time: the service may start later.
                    match Desk::open(bus.as_deref()).await {
                        Ok(open) => desk = Some(open),
                        Err(why) => {
                            settle(Err(unavailable(&why)));
                            continue;
                        }
                    }
                }
                let Some(at) = &mut desk else { continue };
                let names = asked.actions.iter().map(|(name, _)| name.clone());
                buttons.insert(asked.id, names.collect());
                let shown = at.show(&asked).await;
                if shown.is_err() {
                    buttons.remove(&asked.id);
                    // The bus may be gone: another next time.
                    desk = None;
                }
                settle(shown.map(|()| serde_json::Value::Null).map_err(failed));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    /// A desktop's service that repeats what it is asked.
    struct Stand(Sender<String>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Stand {
        fn get_capabilities(&self) -> Vec<String> {
            vec!["actions".to_owned(), "body-markup".to_owned()]
        }

        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app_name: &str,
            replaces_id: u32,
            _app_icon: &str,
            summary: &str,
            body: &str,
            actions: Vec<String>,
            hints: HashMap<String, Value<'_>>,
            _expire_timeout: i32,
        ) -> u32 {
            let quiet = hints.contains_key("suppress-sound");
            let said = format!("{replaces_id} {summary} {body} {actions:?} {quiet}");
            self.0.send(said).unwrap();
            if replaces_id == 0 {
                7
            } else {
                replaces_id
            }
        }

        fn close_notification(&self, id: u32) {
            self.0.send(format!("close {id}")).unwrap();
        }
    }

    /// A session bus of the test's own, without the machine's service files:
    /// they would start the desktop's real notification service on it.
    const BUS: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

    /// Stopped with the test, failed or not.
    struct Bus(Child, std::path::PathBuf);

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
            let _ = std::fs::remove_file(&self.1);
        }
    }

    fn next<T>(from: &Receiver<T>) -> T {
        from.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn shows_replaces_closes_and_hears_the_clicks() {
        let config = std::env::temp_dir().join(format!("orbit-bus-{}.conf", std::process::id()));
        std::fs::write(&config, BUS).unwrap();
        let bus = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(&config)
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn();
        let Ok(bus) = bus else {
            let _ = std::fs::remove_file(&config);
            eprintln!("skipped: there is no dbus-daemon");
            return;
        };
        let mut bus = Bus(bus, config);
        let mut address = String::new();
        let mut out = BufReader::new(bus.0.stdout.take().unwrap());
        out.read_line(&mut address).unwrap();
        let address = address.trim().to_owned();

        let (tell, told) = channel();
        let tell: Tell = Arc::new(move |id, what| tell.send((id, what)).unwrap());
        let system = System::on(Some(address.clone()), tell).unwrap();
        let show = |id: i64, key: &str| {
            let (settle, settled) = channel();
            let asked = Asked {
                id,
                key: key.to_owned(),
                title: format!("t{id}"),
                body: "a <b> & c".to_owned(),
                silent: id == 2,
                actions: vec![("yes".to_owned(), "Yes!".to_owned())],
            };
            system.show(asked, Box::new(move |answer| settle.send(answer).unwrap()));
            next(&settled)
        };
        // The desktop has no such service yet.
        let refused = show(1, "a").unwrap_err();
        assert_eq!(refused.code, "E_ORBIT_NOTIFICATIONS_UNAVAILABLE");

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (say, said) = channel();
        const PATH: &str = "/org/freedesktop/Notifications";
        const NAME: &str = "org.freedesktop.Notifications";
        let desktop = runtime
            .block_on(async {
                zbus::connection::Builder::address(address.as_str())?
                    .name(NAME)?
                    .serve_at(PATH, Stand(say))?
                    .build()
                    .await
            })
            .unwrap();
        let signal = |name: &str, id: u32, action: Option<&str>| {
            let none = None::<&str>;
            runtime
                .block_on(async {
                    match action {
                        Some(action) => {
                            desktop
                                .emit_signal(none, PATH, NAME, name, &(id, action))
                                .await
                        }
                        None => {
                            desktop
                                .emit_signal(none, PATH, NAME, name, &(id, 2u32))
                                .await
                        }
                    }
                })
                .unwrap();
        };
        show(1, "a").unwrap();
        let buttons = r#"["default", "", "0", "Yes!"]"#;
        let body = "a &lt;b&gt; &amp; c";
        assert_eq!(next(&said), format!("0 t1 {body} {buttons} false"));
        show(2, "a").unwrap();
        assert_eq!(next(&said), format!("7 t2 {body} {buttons} true"));
        // Another app's, then its own.
        signal("ActionInvoked", 9, Some("default"));
        signal("ActionInvoked", 7, Some("0"));
        assert_eq!(next(&told), (2, Told::Chose("yes".to_owned())));
        signal("ActionInvoked", 7, Some("default"));
        assert_eq!(next(&told), (2, Told::Clicked));
        signal("NotificationClosed", 7, None);
        assert_eq!(next(&told), (2, Told::Closed));
        show(3, "a").unwrap();
        assert!(next(&said).starts_with("0 t3 "));
        system.close("a".to_owned());
        assert_eq!(next(&said), "close 7");
    }
}
