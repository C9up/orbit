//! Where the mouse is over the window, asked of the system: while files are
//! dragged from another app, winit tells of the files and not of the mouse.

use winit::window::Window;

/// In physical px from the window's top left; None where it cannot be told.
pub fn over(window: &Window) -> Option<(f64, f64)> {
    system::over(window)
}

#[cfg(target_os = "linux")]
mod system {
    use std::cell::OnceCell;

    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    thread_local! {
        static X11: OnceCell<Option<RustConnection>> = const { OnceCell::new() };
    }

    pub fn over(window: &Window) -> Option<(f64, f64)> {
        let id = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok()?,
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            // Wayland, where winit tells of no file either.
            _ => return None,
        };
        X11.with(|kept| {
            let connection = kept.get_or_init(|| x11rb::connect(None).ok().map(|(c, _)| c));
            let at = connection.as_ref()?.query_pointer(id).ok()?.reply().ok()?;
            Some((f64::from(at.win_x), f64::from(at.win_y)))
        })
    }
}

#[cfg(windows)]
mod system {
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    pub fn over(window: &Window) -> Option<(f64, f64)> {
        let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: `at` outlives both calls, and the window is this thread's.
        let told = unsafe {
            GetCursorPos(&mut at) != 0 && ScreenToClient(handle.hwnd.get() as HWND, &mut at) != 0
        };
        told.then(|| (f64::from(at.x), f64::from(at.y)))
    }
}

#[cfg(target_os = "macos")]
mod system {
    use objc2_app_kit::NSView;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    pub fn over(window: &Window) -> Option<(f64, f64)> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit's own view, alive as long as `window`, on its thread.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        let at = view.window()?.mouseLocationOutsideOfEventStream();
        // The view counts from its top, as winit makes it.
        let at = view.convertPoint_fromView(at, None);
        let scale = window.scale_factor();
        Some((at.x * scale, at.y * scale))
    }
}
