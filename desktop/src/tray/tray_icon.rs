//! Windows' notification area and a Mac's menu bar.

use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::Look;
use crate::sysmenu;
use crate::window::{post, Post};

pub struct Icon(TrayIcon);

fn menu(look: &Look) -> Result<Box<muda::Menu>, String> {
    let menu = muda::Menu::new();
    sysmenu::fill(&look.items, &|item| menu.append(item)).map_err(|e| e.to_string())?;
    Ok(Box::new(menu))
}

impl Icon {
    pub fn new(look: Look) -> Result<Icon, String> {
        const SIDE: u32 = 32;
        sysmenu::listen();
        TrayIconEvent::set_event_handler(Some(|event| {
            // On a Mac a click opens the menu, as it does of every other icon.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if cfg!(windows) {
                    post(Post::Raise(0));
                }
            }
        }));
        let pixels = super::icon(SIDE).into_raw();
        let icon = tray_icon::Icon::from_rgba(pixels, SIDE, SIDE).map_err(|e| e.to_string())?;
        TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(&look.title)
            .with_menu(menu(&look)?)
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .build()
            .map(Icon)
            .map_err(|e| e.to_string())
    }

    pub fn change(&mut self, look: Look) -> Result<(), String> {
        self.0.set_menu(Some(menu(&look)?));
        self.0
            .set_tooltip(Some(&look.title))
            .map_err(|e| e.to_string())
    }

    pub const fn shown(&self) -> bool {
        true
    }
}
