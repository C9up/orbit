//! `OrbitNotifications`: the system's notifications (js/notifications.ts).
//! What each system does of them is in `notify/`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{json, Value};

use crate::modules::{Emit, Failure, Module, Settle};
use crate::window::{post, Post};

#[cfg_attr(windows, path = "notify/windows.rs")]
#[cfg_attr(target_os = "macos", path = "notify/macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "notify/linux.rs")]
mod system;

/// One to show.
#[derive(Debug, Default)]
struct Asked {
    /// The app's number for it.
    id: i64,
    /// Another with the same key takes its place.
    key: String,
    title: String,
    body: String,
    silent: bool,
    /// Its buttons: what the app calls them, and what is written on them.
    actions: Vec<(String, String)>,
}

/// What the user did of one.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    Clicked,
    Chose(String),
    Closed,
}

type Tell = Arc<dyn Fn(i64, Told) + Send + Sync>;

pub struct Notifications {
    system: system::System,
    /// Those the user may still act on, with their keys.
    live: Arc<Mutex<Vec<(i64, String)>>>,
    tell: Tell,
}

fn failed(why: impl std::fmt::Display) -> Failure {
    Failure::new(
        "E_ORBIT_NOTIFICATIONS_FAILED",
        format!("the notification was not shown: {why}"),
    )
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn denied() -> Failure {
    Failure::new(
        "E_ORBIT_NOTIFICATIONS_DENIED",
        "the user does not want the app's notifications",
    )
}

/// The app's icon as a file, which is what the systems take.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn icon() -> Option<PathBuf> {
    let icon = crate::splash::icon()?;
    let folder = crate::folders::cache("notifications").ok()?;
    crate::folders::make(&folder).ok()?;
    let file = folder.join("icon.png");
    icon.save(&file).ok()?;
    Some(file)
}

impl Asked {
    fn read(id: i64, said: &Value) -> Asked {
        // No system takes a zero in a text.
        let text = |value: &Value| value.as_str().unwrap_or("").replace('\0', "");
        let actions = said["actions"].as_array().map_or(&[][..], Vec::as_slice);
        let tag = text(&said["tag"]);
        Asked {
            id,
            key: if tag.is_empty() {
                format!("id-{id}")
            } else {
                format!("tag-{tag}")
            },
            title: text(&said["title"]),
            body: text(&said["body"]),
            silent: said["silent"] == true,
            actions: actions
                .iter()
                .map(|action| (text(&action["id"]), text(&action["label"])))
                .collect(),
        }
    }
}

impl Notifications {
    pub fn new(emit: Emit) -> Result<Notifications, String> {
        let live: Arc<Mutex<Vec<(i64, String)>>> = Arc::default();
        let known = live.clone();
        let tell: Tell = Arc::new(move |id, told| {
            // Once it is acted on, it is over.
            let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(at) = known.iter().position(|(one, _)| *one == id) else {
                return;
            };
            known.remove(at);
            drop(known);
            if told == Told::Clicked {
                post(Post::Raise(0));
            }
            emit(
                "told",
                match told {
                    Told::Clicked => json!({ "id": id, "clicked": true }),
                    Told::Chose(action) => json!({ "id": id, "clicked": true, "action": action }),
                    Told::Closed => json!({ "id": id, "clicked": false }),
                },
            );
        });
        Ok(Notifications {
            system: system::System::new(tell.clone())?,
            live,
            tell,
        })
    }
}

impl Module for Notifications {
    fn methods(&self) -> &'static [&'static str] {
        &["close"]
    }

    fn promises(&self) -> &'static [&'static str] {
        &["show"]
    }

    fn call(&self, _method: usize, args: &[Value]) -> Result<Value, String> {
        let id = args.first().and_then(Value::as_i64).unwrap_or(0);
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let key = live.iter().find(|(one, _)| *one == id);
        let key = key.map(|(_, key)| key.clone());
        drop(live);
        if let Some(key) = key {
            self.system.close(key);
            (self.tell)(id, Told::Closed);
        }
        Ok(Value::Null)
    }

    fn start(&self, _method: usize, args: Vec<Value>, settle: Settle) {
        let id = args.first().and_then(Value::as_i64).unwrap_or(0);
        let asked = Asked::read(id, args.get(1).unwrap_or(&Value::Null));
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let replaced = live.iter().find(|(_, key)| *key == asked.key);
        let replaced = replaced.map(|(one, _)| *one);
        live.push((id, asked.key.clone()));
        drop(live);
        if let Some(replaced) = replaced {
            (self.tell)(replaced, Told::Closed);
        }
        let live = self.live.clone();
        self.system.show(
            asked,
            Box::new(move |answer| {
                if answer.is_err() {
                    let mut live = live.lock().unwrap_or_else(PoisonError::into_inner);
                    live.retain(|(one, _)| *one != id);
                }
                settle(answer);
            }),
        );
    }
}

/// The app closes: what the user could not act on any more goes with it.
pub fn leave() {
    system::leave();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_the_one_it_replaces() {
        let said = json!({
            "title": "a\0b", "body": 3, "silent": true,
            "actions": [{ "id": "yes", "label": "Yes" }],
        });
        let asked = Asked::read(4, &said);
        assert_eq!((asked.key.as_str(), asked.title.as_str()), ("id-4", "ab"));
        assert_eq!((asked.body.as_str(), asked.silent), ("", true));
        assert_eq!(asked.actions, [("yes".to_owned(), "Yes".to_owned())]);
        let tagged = Asked::read(5, &json!({ "title": "a", "tag": "id-4" }));
        assert_eq!(tagged.key, "tag-id-4");
    }
}
