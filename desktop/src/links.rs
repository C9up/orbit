//! What opens outside the app: a page in the user's browser, a message to an
//! address in their mail program.

use std::io;

use reqwest::Url;

/// Never `file:` nor a program's own scheme: a link can come from data.
const SCHEMES: [&str; 4] = ["http", "https", "mailto", "tel"];

pub fn read(url: &str) -> Result<Url, String> {
    let read = Url::parse(url).map_err(|why| format!("{url}: {why}"))?;
    if SCHEMES.contains(&read.scheme()) {
        Ok(read)
    } else {
        Err(format!("{url}: only {} open", SCHEMES.join(", ")))
    }
}

#[cfg(unix)]
pub fn open(url: &Url) -> io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut opened = std::process::Command::new(program)
        .arg(url.as_str())
        .spawn()?;
    std::thread::spawn(move || opened.wait());
    Ok(())
}

#[cfg(windows)]
pub fn open(url: &Url) -> io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url.as_str()));
    // The browser may take its time to answer.
    std::thread::Builder::new().spawn(move || {
        // SAFETY: both strings end with a 0 and outlive the call.
        let said = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // As documented: up to 32 is an error.
        if said as usize <= 32 {
            eprintln!("the link did not open: {}", said as usize);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_browser_or_a_mail_program_takes_opens() {
        for url in [
            "https://c9up.com/a?b=c&d",
            "http://localhost:3000",
            "mailto:a@b.c",
            "tel:+41",
        ] {
            assert!(read(url).is_ok(), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ms-settings:a",
            "/page",
            "-x",
            "",
        ] {
            assert!(read(url).is_err(), "{url}");
        }
    }
}
