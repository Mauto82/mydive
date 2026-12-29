//! The files File Explorer and the desktop show and have selected, and the program each opens in:
//! a script or a shortcut to a terminal must not be opened by a click or a Return.

use std::path::Path;

use mydive_core::platform::bundle_name;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, IServiceProvider, STGM_READ,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, IFolderView2, IShellBrowser, IShellItem,
    IShellLinkW, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser, SIGDN, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellLink, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
use windows::core::{HSTRING, Interface, PWSTR};

use super::apps::{Com, owned};
use super::{elements, window_list};

/// Files looked at in one folder, and items of a selection.
const ITEMS_MAX: i32 = 2000;
const SELECTED_MAX: u32 = 64;

/// The view of a File Explorer window (of the tab that shows), or of the desktop.
fn view_of(window: HWND) -> Option<IFolderView2> {
    let all: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
    let browser = |d: &windows::Win32::System::Com::IDispatch| -> Option<IShellBrowser> {
        let services: IServiceProvider = d.cast().ok()?;
        unsafe { services.QueryService(&SID_STopLevelBrowser) }.ok()
    };
    let view = |b: &IShellBrowser| -> Option<IFolderView2> {
        unsafe { b.QueryActiveShellView() }.ok()?.cast().ok()
    };
    match window_list::class(window).as_str() {
        "Progman" | "WorkerW" => {
            let (none, mut handle) = (VARIANT::default(), 0);
            let desktop = unsafe {
                all.FindWindowSW(&none, &none, SWC_DESKTOP, &mut handle, SWFO_NEEDDISPATCH)
            };
            view(&browser(&desktop.ok()?)?)
        }
        "CabinetWClass" => {
            let count = unsafe { all.Count() }.ok()?;
            (0..count).find_map(|i| {
                let d = unsafe { all.Item(&VARIANT::from(i)) }.ok()?;
                let app: IWebBrowserApp = d.cast().ok()?;
                let of = unsafe { app.HWND() }.ok()?;
                if of.0 != window.0 as isize {
                    return None;
                }
                // Every tab has the window's handle; only one is shown.
                let b = browser(&d)?;
                let tab = unsafe { b.GetWindow() }.ok()?;
                unsafe { IsWindowVisible(tab) }
                    .as_bool()
                    .then(|| view(&b))?
            })
        }
        _ => None,
    }
}

fn name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    owned(unsafe { item.GetDisplayName(kind) })
}

/// The File Explorer window or the desktop, when it is in front. A context menu has the keys while
/// the files stay selected under it, and is neither.
fn files_in_front() -> Option<HWND> {
    window_list::foreground().filter(|w| {
        matches!(
            window_list::class(*w).as_str(),
            "CabinetWClass" | "Progman" | "WorkerW"
        )
    })
}

/// The one file selected in the folder in front, when the focused field holds its name: it is
/// being renamed. The search field can have the focus with a file selected.
fn being_renamed(view: &IFolderView2) -> Option<IShellItem> {
    let (value, _) = elements::focused_text()?;
    let items = unsafe { view.GetSelection(false) }.ok()?;
    if unsafe { items.GetCount() }.ok()? != 1 {
        return None;
    }
    let item = unsafe { items.GetItemAt(0) }.ok()?;
    (value == name(&item, SIGDN_NORMALDISPLAY)?).then_some(item)
}

/// The extension of the file being renamed, when the name in the field leaves it out: Explorer
/// adds it to whatever is typed.
pub fn hidden_extension() -> Option<String> {
    let window = files_in_front()?;
    let _com = Com::start();
    let item = being_renamed(&view_of(window)?)?;
    let path = name(&item, SIGDN_FILESYSPATH)?;
    let path = Path::new(&path);
    let ext = path.extension()?.to_str()?;
    let shown = name(&item, SIGDN_NORMALDISPLAY)?;
    (path.file_name()?.to_str()? == format!("{shown}.{ext}")).then(|| ext.to_string())
}

/// The names of the other files of the folder, while one is being renamed.
pub fn names_beside() -> Option<Vec<String>> {
    let window = files_in_front()?;
    let _com = Com::start();
    let view = view_of(window)?;
    let own = name(&being_renamed(&view)?, SIGDN_NORMALDISPLAY)?;
    let count = unsafe { view.ItemCount(SVGIO_ALLVIEW) }
        .ok()?
        .min(ITEMS_MAX);
    let names = (0..count).filter_map(|i| {
        let item: IShellItem = unsafe { view.GetItem(i) }.ok()?;
        name(&item, SIGDN_NORMALDISPLAY)
    });
    Some(names.filter(|n| *n != own).collect())
}

/// The programs the selected files open in, in the window in front.
pub fn selection_opens() -> Vec<String> {
    let Some(window) = files_in_front() else {
        return Vec::new();
    };
    let _com = Com::start();
    let selected = || {
        let items = unsafe { view_of(window)?.GetSelection(false) }.ok()?;
        let count = unsafe { items.GetCount() }.ok()?.min(SELECTED_MAX);
        let openers = (0..count).filter_map(|i| {
            let item = unsafe { items.GetItemAt(i) }.ok()?;
            opener_of(&name(&item, SIGDN_FILESYSPATH)?, 0)
        });
        Some(openers.collect())
    };
    selected().unwrap_or_default()
}

/// The program that opening the file shown with this name starts. Two files can show the same
/// name when extensions are hidden: then the one that runs something counts.
pub fn opener_of_shown(window: HWND, shown: &str) -> Option<String> {
    let _com = Com::start();
    let view = view_of(window)?;
    let count = unsafe { view.ItemCount(SVGIO_ALLVIEW) }
        .ok()?
        .min(ITEMS_MAX);
    let mut openers: Vec<String> = (0..count)
        .filter_map(|i| unsafe { view.GetItem::<IShellItem>(i) }.ok())
        .filter(|item| name(item, SIGDN_NORMALDISPLAY).as_deref() == Some(shown))
        .filter_map(|item| opener_of(&name(&item, SIGDN_FILESYSPATH)?, 0))
        .collect();
    openers.sort_by_key(|o| {
        !crate::WINDOWS
            .apps
            .terminals
            .contains(&bundle_name(o).as_str())
    });
    openers.into_iter().next()
}

/// A program is its own; a shortcut what it leads to; anything else the program Windows opens it
/// with. A folder has none.
fn opener_of(path: &str, depth: u8) -> Option<String> {
    let ext = Path::new(path).extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "exe" | "com" | "scr" => return Some(path.into()),
        // Run by the command prompt, though Windows names the file itself as its program.
        "bat" | "cmd" => return Some(r"C:\Windows\System32\cmd.exe".into()),
        // Opens in an editor, but its menu has Run with PowerShell one click away.
        "ps1" => {
            return Some(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".into());
        }
        "lnk" if depth < 3 => return opener_of(&target_of(path)?, depth + 1),
        _ => {}
    }
    if Path::new(path).is_dir() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let found = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            &HSTRING::from(format!(".{ext}")),
            None,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    let end = (len as usize).saturating_sub(1).min(buf.len());
    found.is_ok().then(|| String::from_utf16_lossy(&buf[..end]))
}

fn target_of(shortcut: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(shortcut), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|c| *c == 0)?;
        (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_and_programs_name_what_runs_them() {
        let opener = |p: &str| opener_of(p, 0).map(|o| bundle_name(&o));
        assert_eq!(opener(r"C:\x\run.BAT").as_deref(), Some("cmd.exe"));
        assert_eq!(
            opener(r"C:\Windows\System32\cmd.exe").as_deref(),
            Some("cmd.exe")
        );
        assert_eq!(opener(r"C:\x\a.ps1").as_deref(), Some("powershell.exe"));
        assert_eq!(opener(r"C:\x\folder"), None);
    }
}
