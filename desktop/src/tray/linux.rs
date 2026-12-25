//! Linux: a StatusNotifierItem, over D-Bus. KDE shows them, as do Xfce,
//! Cinnamon and others; GNOME with an extension.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};
use ksni::TrayMethods;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use super::Look;
use crate::menu::Act;
use crate::menubar::Asked;
use crate::window::{post, Post};

pub struct Icon {
    looks: UnboundedSender<Look>,
    shown: Arc<AtomicBool>,
}

impl Icon {
    pub fn new(look: Look) -> Result<Icon, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let (looks, next) = unbounded_channel();
        let shown = Arc::new(AtomicBool::new(false));
        let item = Item {
            icons: [24, 48].map(pixels).to_vec(),
            look,
            shown: shown.clone(),
        };
        std::thread::Builder::new()
            .name("orbit-tray".to_owned())
            .spawn(move || runtime.block_on(serve(item, next)))
            .map_err(|e| e.to_string())?;
        Ok(Icon { looks, shown })
    }

    pub fn change(&mut self, look: Look) -> Result<(), String> {
        self.looks
            .send(look)
            .map_err(|_| "its thread stopped".to_owned())
    }

    pub fn shown(&self) -> bool {
        self.shown.load(Ordering::Acquire)
    }
}

/// Until the app wants it no more.
async fn serve(item: Item, mut looks: UnboundedReceiver<Look>) {
    let shown = item.shown.clone();
    // Unless it hears otherwise while it registers.
    shown.store(true, Ordering::Release);
    // A panel may start after the app.
    let handle = match item.assume_sni_available(true).spawn().await {
        Ok(handle) => handle,
        Err(why) => {
            shown.store(false, Ordering::Release);
            eprintln!("the icon by the clock failed: {why}");
            return;
        }
    };
    while let Some(look) = looks.recv().await {
        handle.update(|item| item.look = look).await;
    }
    shown.store(false, Ordering::Release);
    handle.shutdown().await;
}

/// As the protocol has them: ARGB.
fn pixels(side: u32) -> ksni::Icon {
    let mut data = super::icon(side).into_raw();
    for pixel in data.chunks_exact_mut(4) {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: side as i32,
        height: side as i32,
        data,
    }
}

struct Item {
    icons: Vec<ksni::Icon>,
    look: Look,
    shown: Arc<AtomicBool>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        crate::folders::id().unwrap_or("orbit").to_owned()
    }

    fn title(&self) -> String {
        self.look.title.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.look.title.clone(),
            ..ksni::ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        post(Post::Raise(0));
    }

    fn menu(&self) -> Vec<MenuItem<Item>> {
        written(&self.look.items)
    }

    fn watcher_online(&self) {
        self.shown.store(true, Ordering::Release);
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.shown.store(false, Ordering::Release);
        true
    }
}

/// An underscore marks a letter to type: two are one.
fn label(asked: &Asked) -> String {
    asked.entry.label.replace('_', "__")
}

fn written(items: &[Asked]) -> Vec<MenuItem<Item>> {
    let mut out = Vec::new();
    for asked in items {
        let entry = &asked.entry;
        if entry.line {
            out.push(MenuItem::Separator);
        }
        let act = entry.act.clone();
        let choose = move |_: &mut Item| post(Post::Chosen(act.clone()));
        out.push(match (&entry.act, entry.checked) {
            (Act::More, _) => SubMenu {
                label: label(asked),
                enabled: entry.enabled && !asked.items.is_empty(),
                submenu: written(&asked.items),
                ..SubMenu::default()
            }
            .into(),
            (_, Some(checked)) => CheckmarkItem {
                label: label(asked),
                enabled: entry.enabled,
                checked,
                activate: Box::new(choose),
                ..CheckmarkItem::default()
            }
            .into(),
            _ => StandardItem {
                label: label(asked),
                enabled: entry.enabled,
                activate: Box::new(choose),
                ..StandardItem::default()
            }
            .into(),
        });
    }
    out
}
