//! Formatting helpers and platform integration (Explorer, opening files).

use std::path::{Path, PathBuf};

pub fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.2} {}", UNITS[u])
    }
}

pub fn fmt_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn fmt_pct(f: f64) -> String {
    let p = f * 100.0;
    if p >= 10.0 || p == 0.0 {
        format!("{p:.1} %")
    } else {
        format!("{p:.2} %")
    }
}

/// Turns user input into a scannable directory path.
pub fn normalize_input_path(input: &str) -> PathBuf {
    let s = input.trim().trim_matches('"');
    #[cfg(windows)]
    {
        // "C:" means "current directory on C:", the user means the drive root.
        if s.len() == 2 && s.ends_with(':') {
            return PathBuf::from(format!("{s}\\"));
        }
    }
    PathBuf::from(s)
}

/// Roots offered as quick buttons in the toolbar.
pub fn quick_roots() -> Vec<String> {
    #[cfg(windows)]
    {
        // A: and B: are skipped: probing a legacy floppy can block for seconds.
        (b'C'..=b'Z')
            .map(|l| format!("{}:\\", l as char))
            .filter(|p| Path::new(p).is_dir())
            .collect()
    }
    #[cfg(not(windows))]
    {
        let mut v = vec!["/".to_string()];
        if let Some(home) = std::env::var_os("HOME") {
            v.push(home.to_string_lossy().into_owned());
        }
        v
    }
}

/// Opens Explorer with the item selected.
pub fn show_in_explorer(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let target = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

/// Opens a folder in Explorer, or a file with its default application.
pub fn open_path(path: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

/// Native folder picker (Windows); `None` elsewhere or when cancelled.
pub fn pick_folder(start: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut d = rfd::FileDialog::new().set_title("Select folder to scan");
        let p = Path::new(start.trim());
        if !start.trim().is_empty() && p.is_dir() {
            d = d.set_directory(p);
        }
        d.pick_folder()
    }
    #[cfg(not(windows))]
    {
        let _ = start;
        None
    }
}

/// Shows a blocking error message box. Used where the app window cannot be
/// shown (startup failure, crash); without it a GUI exe would exit silently.
pub fn show_error(title: &str, message: &str) {
    #[cfg(windows)]
    {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(title)
            .set_description(message)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    #[cfg(not(windows))]
    eprintln!("{title}: {message}");
}
