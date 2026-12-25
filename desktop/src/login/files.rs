//! Linux: an entry in `~/.config/autostart`, as every desktop reads them.
//! macOS: a launch agent, in `~/Library/LaunchAgents`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{Kept, HIDDEN};

const MAC: bool = cfg!(target_os = "macos");

fn file(id: &str) -> Option<PathBuf> {
    if MAC {
        let home = dirs::home_dir()?;
        return Some(home.join(format!("Library/LaunchAgents/{id}.plist")));
    }
    Some(dirs::config_dir()?.join(format!("autostart/{id}.desktop")))
}

fn written(id: &str, program: &str, hidden: bool) -> String {
    let name = crate::APP_NAME.unwrap_or(id);
    match MAC {
        true => agent(id, program, hidden),
        false => entry(name, program, hidden),
    }
}

/// As the Desktop Entry Specification has it: the command's quotes, then those
/// of any value.
fn entry(name: &str, program: &str, hidden: bool) -> String {
    let value = |text: &str| text.replace('\\', "\\\\");
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    let exec = value(&format!("\"{quoted}\""));
    let hidden = if hidden {
        format!(" {HIDDEN}")
    } else {
        String::new()
    };
    // Uninstalled, the app leaves this behind: `TryExec` has it not heeded.
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nTryExec={}\nExec={exec}{hidden}\nTerminal=false\n",
        value(name),
        value(program),
    )
}

fn agent(id: &str, program: &str, hidden: bool) -> String {
    let text = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;");
    let hidden = match hidden {
        true => format!("\n\t\t<string>{HIDDEN}</string>"),
        false => String::new(),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>{hidden}
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
        text(id),
        text(program),
    )
}

/// What a file says. Desktops add lines of theirs to it, to turn it off.
fn said(text: &str, id: &str, program: &str) -> Kept {
    let lines = || text.lines().map(str::trim);
    let off = ["Hidden=true", "X-GNOME-Autostart-enabled=false"];
    let hidden = lines().any(|line| {
        (line.starts_with("Exec=") && line.ends_with(HIDDEN))
            || line == format!("<string>{HIDDEN}</string>")
    });
    let run = |line: &&str| line.starts_with("Exec=") || line.starts_with("<string>");
    let wanted = written(id, program, hidden);
    let mut wanted = wanted.lines().map(str::trim).filter(run);
    Kept {
        on: !lines().any(|line| off.contains(&line)),
        hidden,
        ours: wanted.all(|line| lines().any(|kept| kept == line)),
    }
}

pub fn read(id: &str, program: &Path) -> Option<Kept> {
    let text = std::fs::read_to_string(file(id)?).ok()?;
    Some(said(&text, id, program.to_str()?))
}

pub fn write(id: &str, program: &Path, hidden: bool) -> Result<(), String> {
    let program = program
        .to_str()
        .filter(|path| !path.contains(char::is_control))
        .ok_or("the app is in a folder whose name cannot be written")?;
    let file = file(id).ok_or("the system names no folder")?;
    let put = || {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Whole, or as it was. No desktop reads a file named so.
        let new = file.with_extension("new");
        std::fs::write(&new, written(id, program, hidden))?;
        std::fs::rename(&new, &file)
    };
    put().map_err(|e: std::io::Error| format!("{}: {e}", file.display()))
}

pub fn remove(id: &str) -> Result<(), String> {
    let Some(file) = file(id) else { return Ok(()) };
    match std::fs::remove_file(&file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_runs_the_program_wherever_it_is() {
        let text = entry("A\\B", "/a b/$c\\50%", true);
        assert!(text.contains("\nName=A\\\\B\n"));
        assert!(text.contains("\nTryExec=/a b/$c\\\\50%\n"));
        assert!(text.contains("\nExec=\"/a b/\\\\$c\\\\\\\\50%%\" --hidden\n"));
        assert!(entry("A", "/a", false).contains("\nExec=\"/a\"\n"));
    }

    #[test]
    fn an_agent_runs_the_program_wherever_it_is() {
        let text = agent("com.a", "/A & B.app/a", true);
        assert!(text.contains("<string>/A &amp; B.app/a</string>\n\t\t<string>--hidden</string>"));
        assert!(!agent("com.a", "/a", false).contains(HIDDEN));
    }

    #[test]
    fn reads_what_it_wrote_and_what_the_user_changed() {
        let kept = |on, hidden, ours| Kept { on, hidden, ours };
        for hidden in [true, false] {
            let text = written("com.a", "/a b/c", hidden);
            assert_eq!(said(&text, "com.a", "/a b/c"), kept(true, hidden, true));
            assert_eq!(said(&text, "com.a", "/moved"), kept(true, hidden, false));
        }
        let text = written("com.a", "/a", true);
        for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            let text = format!("{text}{off}\n");
            assert_eq!(said(&text, "com.a", "/a"), kept(false, true, true));
        }
    }
}
