//! Apps by the names the Start menu shows, opened or brought to the front.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use mydive_core::platform::bundle_name;
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LMENU,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHCreateItemFromParsingName,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, Interface, PWSTR, w};

use super::elements;
use super::keyboard::{self, send};
use super::window_list;
use crate::{manifest, panes};

/// The Settings app in the apps folder: its name there follows the system's language.
const SETTINGS: &str = "windows.immersivecontrolpanel_cw5n1h2txyewy!";
const EXPLORER: &str = "microsoft.windows.explorer";

#[derive(Debug, Clone)]
pub struct App {
    pub name: String,
    /// What Windows opens: its item in the apps folder, or a program's path.
    pub open: String,
    /// The program whose windows are the app's.
    pub exe: String,
}

/// COM for the current thread, for as long as it is held.
pub struct Com(bool);

impl Com {
    pub fn start() -> Self {
        // An error means the thread already has it, in another mode: it works, and is not ours to
        // close.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn owned(s: windows::core::Result<PWSTR>) -> Option<String> {
    let s = s.ok()?;
    let out = unsafe { s.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(s.0.cast())) };
    out
}

/// What the Start menu lists: installed programs and packaged apps. Documents, web links and
/// scripts have no program of their own and are left out.
fn installed() -> Result<Vec<App>> {
    let _com = Com::start();
    let folder: IShellItem = unsafe { SHCreateItemFromParsingName(w!("shell:AppsFolder"), None) }?;
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems) }?;
    let mut out = Vec::new();
    loop {
        let mut one = [None];
        let mut got = 0;
        let next = unsafe { items.Next(&mut one, Some(&mut got)) };
        let Some(item) = one[0].take().filter(|_| next.is_ok() && got == 1) else {
            break;
        };
        let Some(name) = owned(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }) else {
            continue;
        };
        let Some(id) = owned(unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) }) else {
            continue;
        };
        let target = item
            .cast::<IShellItem2>()
            .ok()
            .and_then(|i| owned(unsafe { i.GetString(&PKEY_Link_TargetParsingPath) }));
        let exe = match (target, id.split_once('!')) {
            // Its target is a folder of the shell, not a program.
            _ if id.eq_ignore_ascii_case(EXPLORER) => Some("explorer.exe".into()),
            (Some(t), _) if !t.is_empty() => Some(t),
            (_, Some((family, app))) => packaged(family, app),
            _ => Some(id.clone()),
        };
        if let Some(exe) = exe.filter(|e| bundle_name(e).ends_with(".exe")) {
            out.push(App {
                name,
                open: format!("shell:AppsFolder\\{id}"),
                exe,
            });
        }
    }
    Ok(out)
}

/// The program of an app in a package, from the package's manifest.
fn packaged(family: &str, app: &str) -> Option<String> {
    let family = HSTRING::from(family);
    let (mut count, mut len) = (0, 0);
    // Only asks how much room the answer takes.
    let _ = unsafe { GetPackagesByPackageFamily(&family, &mut count, None, &mut len, None) };
    if count == 0 {
        return None;
    }
    let mut names = vec![PWSTR::null(); count as usize];
    let mut text = vec![0u16; len as usize];
    let ok = unsafe {
        GetPackagesByPackageFamily(
            &family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut len,
            Some(PWSTR(text.as_mut_ptr())),
        )
    };
    if ok != ERROR_SUCCESS {
        return None;
    }
    let full = names.first()?;
    let mut path = vec![0u16; 1024];
    let mut len = path.len() as u32;
    let ok = unsafe { GetPackagePathByFullName(*full, &mut len, Some(PWSTR(path.as_mut_ptr()))) };
    if ok != ERROR_SUCCESS || len == 0 {
        return None;
    }
    let dir = String::from_utf16_lossy(&path[..len as usize - 1]);
    let xml = std::fs::read(Path::new(&dir).join("AppxManifest.xml")).ok()?;
    let exe = manifest::executable(&String::from_utf8_lossy(&xml), app)?;
    Some(format!("{dir}\\{}", exe.replace('/', "\\")))
}

/// The app a name stands for: a path to a program, else the name the Start menu shows, in the
/// system's language, else its English name or the program's.
pub fn find(name: &str) -> Option<App> {
    let name = name.trim();
    if name.contains(std::path::is_separator) {
        let known = Path::new(name).is_file() && bundle_name(name).ends_with(".exe");
        return known.then(|| App {
            name: name.into(),
            open: name.into(),
            exe: name.into(),
        });
    }
    choose(&installed().ok()?, name).cloned()
}

/// The app of an item of the apps folder, as a taskbar button names it.
pub fn by_id(id: &str) -> Option<App> {
    let open = format!("shell:AppsFolder\\{id}");
    let apps = installed().ok()?;
    apps.into_iter()
        .find(|a| a.open.eq_ignore_ascii_case(&open))
}

fn choose<'a>(apps: &'a [App], name: &str) -> Option<&'a App> {
    let want = name.to_lowercase();
    let want = want.trim_end_matches(".exe");
    let item = |a: &App| a.open.to_lowercase().replace("shell:appsfolder\\", "");
    let program = |a: &App| bundle_name(&a.exe).trim_end_matches(".exe").to_string();
    // "calculator" is Microsoft.WindowsCalculator_8wekyb3d8bbwe!App.
    let package = |a: &App| -> Option<String> {
        let (family, _) = item(a)
            .split_once('!')
            .map(|(f, i)| (f.to_string(), i.to_string()))?;
        let last = family.split('_').next()?.rsplit('.').next()?.to_string();
        Some(last)
    };
    let squeezed = want.replace(' ', "");
    let by = |test: &dyn Fn(&App) -> bool| apps.iter().find(|a| test(a));
    if want == "settings" {
        return by(&|a| item(a).starts_with(SETTINGS));
    }
    if ["explorer", "file explorer", "windows explorer"].contains(&want) {
        return by(&|a| item(a) == EXPLORER);
    }
    by(&|a| a.name.to_lowercase() == want)
        .or_else(|| {
            by(&|a| package(a).is_some_and(|p| p == squeezed || p == format!("windows{squeezed}")))
        })
        .or_else(|| by(&|a| program(a) == want))
}

/// Names that share a word with this one. Only said, never opened: with one app missing the model
/// once did the task in another and reported it done (on the Mac, 2026-12-19).
fn similar(apps: &[App], name: &str) -> Vec<String> {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .map(Into::into)
            .collect()
    };
    let want = words(name);
    let shared = |a: &App| words(&a.name).iter().filter(|w| want.contains(w)).count();
    let mut near: Vec<(usize, String)> = apps
        .iter()
        .map(|a| (shared(a), a.name.clone()))
        .filter(|(n, _)| *n > 0)
        .collect();
    near.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    near.into_iter().map(|(_, name)| name).take(8).collect()
}

/// Brings the app's window to the front, or starts the app when it has none.
pub fn open(name: &str) -> Result<()> {
    let app = find(name).ok_or_else(|| {
        let near = similar(&installed().unwrap_or_default(), name);
        let near = if near.is_empty() {
            String::new()
        } else {
            format!("; similar names: {}", near.join(", "))
        };
        anyhow!("no app is called {name:?} on this computer{near}")
    })?;
    let theirs = bundle_name(&app.exe);
    close_start_menu();
    match window_of(&theirs) {
        Some(h) => {
            to_front(h);
            Ok(())
        }
        None => {
            start(&app.open)?;
            settle(&theirs);
            Ok(())
        }
    }
}

pub fn open_settings(pane: &str) -> Result<()> {
    let address = panes::address(pane).ok_or_else(|| anyhow!("no settings page {pane:?}"))?;
    close_start_menu();
    start(&address)?;
    settle("systemsettings.exe");
    Ok(())
}

/// The Start menu and its search stay above an app opened under them, and take its keys. The model
/// cannot close them itself: they run what is typed, so no key of its goes there.
fn close_start_menu() {
    let open = || {
        window_list::foreground()
            .and_then(window_list::app_of)
            .is_some_and(|e| {
                ["searchhost.exe", "startmenuexperiencehost.exe"]
                    .contains(&bundle_name(&e).as_str())
            })
    };
    // With something in the search field the first Escape only clears it.
    for _ in 0..3 {
        if !open() {
            return;
        }
        let _ = keyboard::combo(&["esc".into()]);
        sleep(Duration::from_millis(400));
    }
}

/// The topmost window of a program, minimised ones too.
fn window_of(program: &str) -> Option<HWND> {
    window_list::titled()
        .into_iter()
        .find(|h| window_list::app_of(*h).is_some_and(|e| bundle_name(&e) == program))
}

/// Waits for the window of an app just started, and brings it to the front when Windows left it
/// behind: one that a running process opens (File Explorer's) only blinks in the taskbar.
fn settle(program: &str) {
    let front = || {
        window_list::foreground()
            .and_then(window_list::app_of)
            .is_some_and(|e| bundle_name(&e) == program)
    };
    for _ in 0..50 {
        sleep(Duration::from_millis(100));
        if let Some(h) = window_of(program) {
            // Most come to the front by themselves, a moment after they appear.
            sleep(Duration::from_millis(400));
            if !front() {
                to_front(h);
            }
            wait_for_keys();
            return;
        }
    }
}

/// Waits until something in the window has the focus: File Explorer draws its frame first, and a
/// shortcut pressed before the rest is there is lost.
fn wait_for_keys() {
    for _ in 0..20 {
        if elements::has_focus() {
            return;
        }
        sleep(Duration::from_millis(100));
    }
}

/// Only for what [`find`] or [`panes::address`] gave: Windows would open a document or a web
/// address just the same.
fn start(what: &str) -> Result<()> {
    let _com = Com::start();
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(what),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // Above 32 is success: the number is an error code dressed as a handle.
    if r.0 as usize <= 32 {
        bail!("Windows could not open {what:?} (error {})", r.0 as usize);
    }
    Ok(())
}

/// Assigned to no key.
const NO_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Windows lets only the program that got the last input change the window in front: a press of a
/// key that means nothing makes it this one, and Alt where that is not enough.
fn to_front(hwnd: HWND) {
    let there = || window_list::foreground() == Some(hwnd);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    for way in [Tap::Nothing, Tap::Alt, Tap::Alt] {
        sleep(Duration::from_millis(100));
        if there() {
            break;
        }
        tap(way);
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
    sleep(Duration::from_millis(100));
    elements::focus_inside(hwnd);
}

#[derive(Clone, Copy)]
pub enum Tap {
    Nothing,
    Alt,
}

pub fn tap(what: Tap) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    let nothing = [key(NO_KEY, false), key(NO_KEY, true)];
    let _ = match what {
        Tap::Nothing => send(&nothing),
        // Alt pressed and released alone opens the window's menus, and the next keys would go
        // there: a key in between prevents it.
        Tap::Alt => send(&[
            key(VK_LMENU, false),
            nothing[0],
            nothing[1],
            key(VK_LMENU, true),
        ]),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str, exe: &str) -> App {
        App {
            name: name.into(),
            open: format!("shell:AppsFolder\\{id}"),
            exe: exe.into(),
        }
    }

    #[test]
    fn an_app_is_found_in_either_language_or_by_its_program() {
        let apps = [
            app(
                "Calcolatrice",
                "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
                r"C:\Program Files\WindowsApps\x\CalculatorApp.exe",
            ),
            app(
                "Impostazioni",
                "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
                r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
            ),
            app("Esplora file", "Microsoft.Windows.Explorer", "explorer.exe"),
            app(
                "Prompt dei comandi",
                r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe",
                r"C:\Windows\System32\cmd.exe",
            ),
            app(
                "Google Chrome",
                "Chrome",
                r"C:\Program Files\Google\Chrome\chrome.exe",
            ),
        ];
        for (asked, exe) in [
            ("Calculator", "calculatorapp.exe"),
            ("calcolatrice", "calculatorapp.exe"),
            ("Settings", "systemsettings.exe"),
            ("File Explorer", "explorer.exe"),
            ("Prompt dei comandi", "cmd.exe"),
            ("cmd", "cmd.exe"),
            ("Chrome", "chrome.exe"),
            ("chrome.exe", "chrome.exe"),
        ] {
            let found = choose(&apps, asked).map(|a| bundle_name(&a.exe));
            assert_eq!(found.as_deref(), Some(exe), "{asked}");
        }
        assert!(choose(&apps, "Photoshop").is_none());
        assert!(choose(&apps, "Google").is_none());
        assert_eq!(similar(&apps, "Google"), ["Google Chrome"]);
    }

    #[test]
    #[ignore = "lists what this computer has"]
    fn the_apps_of_this_computer() {
        let apps = installed().unwrap();
        for a in &apps {
            println!("{} | {} | {}", a.name, a.open, a.exe);
        }
        assert!(apps.len() > 5);
    }
}
