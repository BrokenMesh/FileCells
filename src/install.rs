//! Installing into Program Files with a Start Menu shortcut and an entry in
//! Settings > Apps (Windows only).
//!
//! The GUI never writes to Program Files itself. It starts a second copy of
//! the exe elevated (UAC prompt) with `--install`; that copy does the work,
//! reports the result in a message box and exits. Uninstalling works the same
//! way and is started from Settings > Apps.

use std::path::{Path, PathBuf};
use windows::core::{Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, HWND};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    IShellLinkW, IsUserAnAdmin, SHGetKnownFolderPath, ShellExecuteExW, ShellLink, FOLDERID_CommonPrograms,
    FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};

const INSTALL_ARG: &str = "--install";
const UNINSTALL_ARG: &str = "--uninstall";
/// Uninstall without asking again (the user already confirmed before UAC).
const UNINSTALL_CONFIRMED_ARG: &str = "--uninstall-confirmed";

const APP_DIR: &str = "FileCells";
const EXE_NAME: &str = "FileCells.exe";
const OLD_EXE_NAME: &str = "FileCells.old.exe";
const LINK_NAME: &str = "FileCells.lnk";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FileCells";

// ---------------------------------------------------------------------------
// Paths

fn known_folder(id: &GUID) -> Result<PathBuf, String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.message())?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from).map_err(|e| e.to_string())
    }
}

/// `C:\Program Files\FileCells`
fn install_dir() -> Result<PathBuf, String> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?.join(APP_DIR))
}

/// All users' Start Menu: `C:\ProgramData\Microsoft\Windows\Start Menu\Programs\FileCells.lnk`
fn shortcut_path() -> Result<PathBuf, String> {
    Ok(known_folder(&FOLDERID_CommonPrograms)?.join(LINK_NAME))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
        _ => false,
    }
}

/// What the toolbar should offer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not installed: offer "Install".
    NotInstalled,
    /// Installed, but this is another copy (e.g. a newer download): offer "Update install".
    OtherCopyInstalled,
    /// This process is the installed copy: nothing to offer.
    RunningInstalled,
}

pub fn state() -> State {
    let Ok(dir) = install_dir() else { return State::NotInstalled };
    let installed = dir.join(EXE_NAME);
    if !installed.is_file() {
        return State::NotInstalled;
    }
    match std::env::current_exe() {
        Ok(me) if same_file(&me, &installed) => State::RunningInstalled,
        _ => State::OtherCopyInstalled,
    }
}

// ---------------------------------------------------------------------------
// GUI side: start the elevated helper

pub enum Outcome {
    /// The helper ran; it has already shown its own success or error message.
    Finished { ok: bool },
    /// The user answered "No" in the UAC prompt.
    Cancelled,
    Failed(String),
}

/// Asks for confirmation, then runs `--install` elevated on a background
/// thread. `done` receives the outcome.
pub fn start_install(done: impl FnOnce(Outcome) + Send + 'static) -> bool {
    let dir = install_dir().unwrap_or_else(|_| PathBuf::from(r"C:\Program Files\FileCells"));
    let link = shortcut_path().unwrap_or_default();
    let msg = format!(
        "Install FileCells for all users?\n\n\
         \u{2022} Copies the program to {}\n\
         \u{2022} Adds a Start Menu shortcut ({})\n\
         \u{2022} Adds FileCells to Settings > Apps, where it can be uninstalled\n\n\
         Windows will ask for administrator permission.",
        dir.join(EXE_NAME).display(),
        link.display(),
    );
    if !confirm("Install FileCells", &msg) {
        return false;
    }
    let owner = unsafe { GetForegroundWindow() }.0 as isize;
    std::thread::spawn(move || done(run_elevated(INSTALL_ARG, owner)));
    true
}

fn confirm(title: &str, message: &str) -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(message)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

fn info(title: &str, message: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Starts this exe again with `arg` through the UAC prompt and waits for it.
fn run_elevated(arg: &str, owner: isize) -> Outcome {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    unsafe {
        // ShellExecuteEx may use shell extensions, which need COM on this thread.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let verb = HSTRING::from("runas");
        let file = HSTRING::from(exe.as_os_str());
        let params = HSTRING::from(arg);
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: HWND(owner as *mut _),
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut sei) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Outcome::Cancelled;
            }
            return Outcome::Failed(e.message());
        }
        if sei.hProcess.is_invalid() {
            return Outcome::Finished { ok: true };
        }
        WaitForSingleObject(sei.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(sei.hProcess, &mut code);
        let _ = CloseHandle(sei.hProcess);
        Outcome::Finished { ok: code == 0 }
    }
}

// ---------------------------------------------------------------------------
// Command line: the elevated helper and the uninstaller

/// Handles `--install` / `--uninstall`. Returns the process exit code if the
/// command line was one of those, `None` to start the normal GUI.
pub fn handle_command_line() -> Option<i32> {
    let arg = std::env::args().nth(1)?;
    let code = match arg.as_str() {
        INSTALL_ARG => {
            if !is_admin() {
                crate::util::show_error("FileCells", "Installing needs administrator rights.");
                return Some(1);
            }
            match install() {
                Ok(exe) => {
                    info(
                        "FileCells installed",
                        &format!(
                            "FileCells was installed to\n{}\n\n\
                             Start it from the Start Menu (search for \"FileCells\"). \
                             The downloaded copy is no longer needed.\n\n\
                             To remove FileCells later: Settings > Apps > Installed apps > FileCells > Uninstall.",
                            exe.display()
                        ),
                    );
                    0
                }
                Err(e) => {
                    crate::util::show_error("FileCells could not be installed", &e);
                    1
                }
            }
        }
        UNINSTALL_ARG | UNINSTALL_CONFIRMED_ARG => {
            if arg == UNINSTALL_ARG
                && !confirm("Uninstall FileCells", "Remove FileCells from this computer?")
            {
                return Some(1);
            }
            if !is_admin() {
                // Settings > Apps starts the uninstaller without elevation.
                return Some(match run_elevated(UNINSTALL_CONFIRMED_ARG, 0) {
                    Outcome::Finished { ok: true } => 0,
                    Outcome::Finished { ok: false } | Outcome::Cancelled => 1,
                    Outcome::Failed(e) => {
                        crate::util::show_error("FileCells could not be uninstalled", &e);
                        1
                    }
                });
            }
            match uninstall() {
                Ok(reboot) => {
                    let mut m = String::from("FileCells was removed.");
                    if reboot {
                        m.push_str(
                            "\n\nThe program file was still in use; it is deleted when Windows restarts.",
                        );
                    }
                    info("FileCells uninstalled", &m);
                    0
                }
                Err(e) => {
                    crate::util::show_error("FileCells could not be uninstalled", &e);
                    1
                }
            }
        }
        _ => return None,
    };
    Some(code)
}

fn is_admin() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Copies the running exe to Program Files, creates the Start Menu shortcut
/// and the Settings > Apps entry. Returns the installed exe path.
fn install() -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| format!("Cannot find the running program: {e}"))?;
    let dir = install_dir()?;
    let dst = dir.join(EXE_NAME);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;

    if !same_file(&src, &dst) {
        if dst.exists() {
            // A running installed copy cannot be overwritten, but it can be
            // renamed out of the way and deleted later.
            let old = dir.join(OLD_EXE_NAME);
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&dst, &old).map_err(|e| format!("Cannot replace {}: {e}", dst.display()))?;
            if std::fs::remove_file(&old).is_err() {
                delete_on_reboot(&old);
            }
        }
        std::fs::copy(&src, &dst).map_err(|e| format!("Cannot copy to {}: {e}", dst.display()))?;
    }

    let link = shortcut_path()?;
    create_shortcut(&dst, &link).map_err(|e| format!("Cannot create the shortcut {}: {e}", link.display()))?;
    write_uninstall_entry(&dst, &dir).map_err(|e| format!("Cannot add FileCells to Settings > Apps: {e}"))?;
    Ok(dst)
}

/// Removes shortcut, Settings entry and files. Returns `true` if some files
/// could only be scheduled for deletion at the next restart.
fn uninstall() -> Result<bool, String> {
    let link = shortcut_path()?;
    if let Err(e) = std::fs::remove_file(&link) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Cannot remove the shortcut {}: {e}", link.display()));
        }
    }

    let r = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(UNINSTALL_KEY)) };
    if r.is_err() && r != ERROR_FILE_NOT_FOUND {
        return Err(format!("Cannot remove the Settings > Apps entry: {}", r.to_hresult().message()));
    }

    let dir = install_dir()?;
    let mut reboot = false;
    for name in [EXE_NAME, OLD_EXE_NAME] {
        let f = dir.join(name);
        if f.exists() && std::fs::remove_file(&f).is_err() {
            // Uninstalling from the installed copy itself: it is running.
            delete_on_reboot(&f);
            reboot = true;
        }
    }
    if dir.exists() && std::fs::remove_dir(&dir).is_err() {
        // Registered after the files, so it runs after them at restart.
        delete_on_reboot(&dir);
    }
    Ok(reboot)
}

fn delete_on_reboot(path: &Path) {
    unsafe {
        let _ = MoveFileExW(&HSTRING::from(path.as_os_str()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

fn create_shortcut(target: &Path, link: &Path) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        sl.SetPath(&HSTRING::from(target.as_os_str())).map_err(|e| e.message())?;
        if let Some(dir) = target.parent() {
            sl.SetWorkingDirectory(&HSTRING::from(dir.as_os_str())).map_err(|e| e.message())?;
        }
        sl.SetDescription(&HSTRING::from("Disk usage analyzer")).map_err(|e| e.message())?;
        let pf: IPersistFile = sl.cast().map_err(|e| e.message())?;
        pf.Save(&HSTRING::from(link.as_os_str()), true).map_err(|e| e.message())?;
    }
    Ok(())
}

fn write_uninstall_entry(exe: &Path, dir: &Path) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(UNINSTALL_KEY),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(|e| e.message())?;

        let set_sz = |name: &str, value: &str| {
            let w: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
            RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(bytes)).ok()
        };
        let set_dword = |name: &str, value: u32| {
            RegSetValueExW(key, &HSTRING::from(name), None, REG_DWORD, Some(&value.to_le_bytes())).ok()
        };
        let exe_s = exe.to_string_lossy();
        let size_kb = std::fs::metadata(exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
        let result = (|| {
            set_sz("DisplayName", "FileCells")?;
            set_sz("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
            set_sz("Publisher", "FileCells")?;
            set_sz("DisplayIcon", &format!("{exe_s},0"))?;
            set_sz("InstallLocation", &dir.to_string_lossy())?;
            set_sz("UninstallString", &format!("\"{exe_s}\" {UNINSTALL_ARG}"))?;
            set_dword("NoModify", 1)?;
            set_dword("NoRepair", 1)?;
            set_dword("EstimatedSize", size_kb)
        })();
        let _ = RegCloseKey(key);
        result.map_err(|e| e.message())
    }
}
