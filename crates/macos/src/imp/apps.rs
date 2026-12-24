//! Apps: by name, by process, and which one is in front.

use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, bail};
use core_foundation::runloop::{CFRunLoopRunInMode, kCFRunLoopDefaultMode};
use objc2_app_kit::{NSRunningApplication, NSWorkspace};

use super::window_list::front_window_pid;

pub fn open(name: &str) -> Result<()> {
    let out = Command::new("open").arg("-a").arg(name).output()?;
    if out.status.success() {
        return Ok(());
    }
    // `open -a` knows apps by their file name only: on an Italian Mac the model asked for
    // Promemoria (Reminders), got an error and did the task in Notes (2026-12-19).
    if let Some(path) = find(name) {
        let again = Command::new("open").arg(&path).output()?;
        if again.status.success() {
            return Ok(());
        }
    }
    bail!("{}", String::from_utf8_lossy(&out.stderr).trim())
}

/// The app a name stands for: its file name, else its name in any language.
pub fn find(name: &str) -> Option<String> {
    let want = format!("{}.app", name.trim_end_matches(".app")).to_lowercase();
    let shown = name.trim_end_matches(".app").to_lowercase();
    let home = std::env::var("HOME").unwrap_or_default();
    let dirs = [
        "/Applications".to_string(),
        "/Applications/Utilities".into(),
        "/System/Applications".into(),
        "/System/Applications/Utilities".into(),
        "/System/Library/CoreServices".into(),
        format!("{home}/Applications"),
    ];
    let by_file = dirs.iter().find_map(|d| {
        std::fs::read_dir(d).ok()?.flatten().find_map(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            (n == want).then(|| e.path().to_string_lossy().into_owned())
        })
    });
    // Then by a translated name (Promemoria, Anteprima, Terminale), read from the app's own
    // localization files: NSFileManager's display name follows the languages of the asking
    // process, and myDive has none but English, so it said Reminders on an Italian Mac.
    by_file.or_else(|| {
        dirs.iter().find_map(|d| {
            std::fs::read_dir(d).ok()?.flatten().find_map(|e| {
                let path = e.path();
                (path.extension()? == "app" && localized_names(&path).contains(&shown))
                    .then(|| path.to_string_lossy().into_owned())
            })
        })
    })
}

/// An app's name in every language it ships (CFBundleDisplayName and CFBundleName), lowercase:
/// from Contents/Resources/InfoPlist.loctable (Apple's apps since macOS 14), else from the
/// InfoPlist.strings of each .lproj (Safari and older apps).
fn localized_names(app: &Path) -> Vec<String> {
    let res = app.join("Contents/Resources");
    let keys = ["CFBundleDisplayName", "CFBundleName"];
    let mut out = Vec::new();
    let mut add = |d: &plist::Dictionary| {
        for k in keys {
            if let Some(v) = d.get(k).and_then(|v| v.as_string()) {
                out.push(v.to_lowercase());
            }
        }
    };
    if let Ok(plist::Value::Dictionary(table)) =
        plist::Value::from_file(res.join("InfoPlist.loctable"))
    {
        for lang in table.values() {
            if let Some(d) = lang.as_dictionary() {
                add(d);
            }
        }
    } else if let Ok(dirs) = std::fs::read_dir(&res) {
        for e in dirs.flatten() {
            let strings = e.path().join("InfoPlist.strings");
            // Binary or XML plists only: old-style text .strings are skipped.
            if let Ok(plist::Value::Dictionary(d)) = plist::Value::from_file(&strings) {
                add(&d);
            }
        }
    }
    out
}

/// The path of a running app's bundle, or of its executable when it has none.
pub fn path_of(app: &NSRunningApplication) -> Option<String> {
    let url = app.bundleURL().or_else(|| app.executableURL())?;
    url.path().map(|p| p.to_string())
}

pub fn app_path_of_pid(pid: i32) -> Option<String> {
    path_of(&*NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?)
}

/// The name an app shows.
pub fn name_of(app: &NSRunningApplication) -> Option<String> {
    app.localizedName().map(|n| n.to_string())
}

/// NSWorkspace's active app. It learns of a change from a notification its run loop delivers: a
/// process that never runs one (the CLI) kept the app that was active at the first call, Terminal,
/// for the whole run, and every keystroke into Freeform was refused (VM, 2026-12-22). One pass of
/// the main run loop, when called there, brings it up to date. The app runs its run loop anyway.
pub fn frontmost_application() -> Option<objc2::rc::Retained<NSRunningApplication>> {
    if objc2::MainThreadMarker::new().is_some() {
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.0, 0) };
    }
    NSWorkspace::sharedWorkspace().frontmostApplication()
}

/// Keeps the main run loop turning until `done`, for a process whose work runs on other threads
/// (the CLI's MCP server): NSWorkspace's active app is updated only through it. Main thread only.
pub fn run_main_loop_until(done: impl Fn() -> bool) {
    while !done() {
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) };
        // With no source attached the call returns at once.
        sleep(Duration::from_millis(50));
    }
}

/// Hands the keyboard to the app whose window is in front, as a click on that window would: a
/// click in myDive's floating HUD makes myDive the active app, and a run should start where the
/// user was. NSApplication deactivate left myDive active (VM, macOS 27). Main thread only.
pub fn give_keys_to_front_app() {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    let Some(pid) = front_window_pid(std::process::id() as i32) else {
        return;
    };
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return;
    };
    let me = objc2_app_kit::NSApplication::sharedApplication(mtm);
    // macOS 14+ activates cooperatively: the active app yields first.
    if objc2::runtime::NSObjectProtocol::respondsToSelector(
        &*me,
        objc2::sel!(yieldActivationToApplication:),
    ) {
        me.yieldActivationToApplication(&app);
    }
    app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn apps_are_found_by_their_translated_name() {
        for (asked, app) in [
            ("Promemoria", "Reminders.app"),
            ("anteprima", "Preview.app"),
            ("Terminale", "Terminal.app"),
            ("Reminders", "Reminders.app"),
        ] {
            let found = find(asked).unwrap_or_default();
            assert!(found.ends_with(app), "{asked}: {found:?}");
        }
        assert_eq!(find("Nessuna app così"), None);
    }
}
