//! The settings' profiles: the user's own instructions, one file each (mydive_store profiles).

use mydive_core::Notice;
use mydive_store::profiles::{Profile, ProfileEntry, Profiles};
use tauri::State;

use crate::{AppState, CmdResult, err};

fn profiles() -> CmdResult<Profiles> {
    Profiles::app().ok_or_else(|| Notice::raw("no app data folder"))
}

#[tauri::command]
pub fn list_profiles() -> CmdResult<Vec<ProfileEntry>> {
    profiles()?.list().map_err(err)
}

#[tauri::command]
pub fn read_profile(file: String) -> CmdResult<Profile> {
    profiles()?.read(&file).map_err(err)
}

/// Saves the profile (a new file when `file` is none) and returns its file.
#[tauri::command]
pub fn save_profile(file: Option<String>, profile: Profile) -> CmdResult<String> {
    profiles()?.save(file.as_deref(), &profile).map_err(err)
}

/// Deletes a profile; when it was the active one, no profile is active any more.
#[tauri::command]
pub fn delete_profile(state: State<AppState>, file: String) -> CmdResult<()> {
    profiles()?.delete(&file).map_err(err)?;
    let store = state.store.lock().unwrap();
    let mut s = store.settings().map_err(err)?;
    if s.profile.as_deref() == Some(file.as_str()) {
        s.profile = None;
        store.save_settings(&s).map_err(err)?;
    }
    Ok(())
}

/// The text of a file the user picked in the page (it never sees the file's path).
#[tauri::command]
pub fn import_profile(text: String, name: String) -> CmdResult<String> {
    profiles()?.import(&text, &name).map_err(err)
}

/// Writes the profile to Downloads and shows it in Finder.
#[tauri::command]
pub fn export_profile(file: String) -> CmdResult<String> {
    let home = std::env::var_os("HOME").ok_or_else(|| Notice::raw("no home folder"))?;
    let downloads = std::path::PathBuf::from(home).join("Downloads");
    let path = profiles()?.export(&file, &downloads).map_err(err)?;
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .status();
    Ok(path.display().to_string())
}
