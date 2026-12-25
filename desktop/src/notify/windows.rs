//! Windows: its toasts, which then wait in the notification centre. They are
//! known by the app's id, that the registry gives a name and an icon.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use windows::core::{Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows::UI::Notifications::{
    NotificationSetting, ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs,
    ToastNotification, ToastNotificationManager,
};

use super::{denied, failed, icon, Asked, Tell, Told};
use crate::modules::{Answer, Failure, Settle};
use crate::worker::Worker;

/// Held as long as they can be clicked: Windows tells the object.
type Shown = Arc<Mutex<HashMap<String, ToastNotification>>>;

pub struct System {
    worker: Worker,
    shown: Shown,
    tell: Tell,
    known: Arc<Mutex<bool>>,
}

impl System {
    pub fn new(tell: Tell) -> Result<System, String> {
        Ok(System {
            worker: Worker::new("orbit-notify").map_err(|e| e.to_string())?,
            shown: Arc::default(),
            tell,
            known: Arc::default(),
        })
    }

    pub fn show(&self, asked: Asked, settle: Settle) {
        let (shown, tell, known) = (self.shown.clone(), self.tell.clone(), self.known.clone());
        let job = move || show(&asked, &shown, &tell, &known);
        self.worker.run(job, settle);
    }

    pub fn close(&self, key: String) {
        let shown = self.shown.clone();
        let job = move || {
            let toast = shown
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
            if let (Some(toast), Some(app)) = (toast, crate::folders::id()) {
                let hide = || {
                    let app = HSTRING::from(app);
                    ToastNotificationManager::CreateToastNotifierWithId(&app)?.Hide(&toast)
                };
                hide().map_err(failed)?;
            }
            Ok(serde_json::Value::Null)
        };
        self.worker.run(job, Box::new(|_| {}));
    }
}

/// Closed, the app hears no click: what is left would do nothing.
pub fn leave() {
    if let Some(app) = crate::folders::id() {
        let clear = || {
            let history = ToastNotificationManager::History()?;
            history.ClearWithId(&HSTRING::from(app))
        };
        let _: windows::core::Result<()> = clear();
    }
}

fn register(app: &str) -> Result<(), Failure> {
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{app}"));
    let write = |name: &str, value: &str| {
        let value = HSTRING::from(value);
        // SAFETY: the strings end with a zero, that the size counts.
        let written = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(name),
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                (value.len() as u32 + 1) * 2,
            )
        };
        match written {
            WIN32_ERROR(0) => Ok(()),
            why => Err(failed(why.to_hresult().message())),
        }
    };
    write("DisplayName", crate::APP_NAME.unwrap_or(app))?;
    if let Some(icon) = icon() {
        write("IconUri", &icon.to_string_lossy())?;
    }
    Ok(())
}

/// In an attribute or a text. What XML has no way to write is left out.
fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push(c),
            c if c < ' ' || ('\u{fffe}'..='\u{ffff}').contains(&c) => {}
            c => out.push(c),
        }
    }
    out
}

fn written(asked: &Asked) -> String {
    let body = match asked.body.as_str() {
        "" => String::new(),
        body => format!("<text>{}</text>", xml(body)),
    };
    let buttons: String = asked
        .actions
        .iter()
        .enumerate()
        .map(|(at, (_, label))| format!(r#"<action content="{}" arguments="{at}"/>"#, xml(label)))
        .collect();
    let actions = if buttons.is_empty() {
        buttons
    } else {
        format!("<actions>{buttons}</actions>")
    };
    let sound = if asked.silent {
        r#"<audio silent="true"/>"#
    } else {
        ""
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text>{body}</binding></visual>{actions}{sound}</toast>"#,
        xml(&asked.title)
    )
}

/// A tag's 64 characters at most, whatever the key is.
fn tag(key: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn show(asked: &Asked, shown: &Shown, tell: &Tell, known: &Mutex<bool>) -> Answer {
    let app = crate::folders::id().ok_or_else(|| {
        Failure::new(
            "E_ORBIT_NO_APP_ID",
            "Windows shows the notifications of an app that has an id",
        )
    })?;
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    if !*known {
        register(app)?;
        *known = true;
    }
    drop(known);
    let make = || -> windows::core::Result<(ToastNotification, bool)> {
        let page = XmlDocument::new()?;
        page.LoadXml(&HSTRING::from(written(asked)))?;
        let toast = ToastNotification::CreateToastNotification(&page)?;
        toast.SetTag(&HSTRING::from(tag(&asked.key)))?;
        let id = asked.id;
        let names: Vec<_> = asked.actions.iter().map(|(name, _)| name.clone()).collect();
        let say = tell.clone();
        toast.Activated(&TypedEventHandler::new(
            move |_, args: windows::core::Ref<'_, windows::core::IInspectable>| {
                let chosen = args.as_ref().and_then(|args| {
                    let args = args.cast::<ToastActivatedEventArgs>().ok()?;
                    let at = args.Arguments().ok()?.to_string().parse::<usize>().ok()?;
                    names.get(at).cloned()
                });
                say(id, chosen.map_or(Told::Clicked, Told::Chose));
                Ok(())
            },
        ))?;
        let say = tell.clone();
        toast.Dismissed(&TypedEventHandler::new(
            move |_, args: windows::core::Ref<'_, ToastDismissedEventArgs>| {
                let reason = args.as_ref().and_then(|args| args.Reason().ok());
                // Out of sight, it waits in the notification centre.
                if reason != Some(ToastDismissalReason::TimedOut) {
                    say(id, Told::Closed);
                }
                Ok(())
            },
        ))?;
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))?;
        // It is not known before the first one of an app.
        let setting = notifier.Setting().unwrap_or(NotificationSetting::Enabled);
        let wanted = setting == NotificationSetting::Enabled;
        if wanted {
            notifier.Show(&toast)?;
        }
        Ok((toast, wanted))
    };
    let (toast, wanted) = make().map_err(failed)?;
    if !wanted {
        return Err(denied());
    }
    let mut shown = shown.lock().unwrap_or_else(PoisonError::into_inner);
    shown.insert(asked.key.clone(), toast);
    Ok(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_is_written_as_xml() {
        let asked = Asked {
            title: "a < \"b\"\u{1}".to_owned(),
            body: "c & d\ne".to_owned(),
            silent: true,
            actions: vec![("x".to_owned(), "Oui \"1\"".to_owned())],
            ..Asked::default()
        };
        assert_eq!(
            written(&asked),
            concat!(
                r#"<toast><visual><binding template="ToastGeneric"><text>a &lt; &quot;b&quot;</text>"#,
                r#"<text>c &amp; d&#10;e</text></binding></visual>"#,
                r#"<actions><action content="Oui &quot;1&quot;" arguments="0"/></actions>"#,
                r#"<audio silent="true"/></toast>"#
            )
        );
        assert!(!written(&Asked::default()).contains("actions"));
        assert_eq!(tag(&"é".repeat(300)).len(), 16);
    }
}
