//! System Settings, opened at a pane.

use std::process::Command;

use anyhow::{Result, anyhow, bail};

pub fn open(pane: &str) -> Result<()> {
    let id = pane_id(pane).ok_or_else(|| anyhow!("no settings pane {pane:?}"))?;
    let out = Command::new("open")
        .arg(format!("x-apple.systempreferences:{id}"))
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The System Settings extension behind each name of [`mydive_core::action::SETTINGS_PANES`],
/// checked one by one in the VM (macOS 26) and on macOS 27: the window title shows the pane.
fn pane_id(pane: &str) -> Option<&'static str> {
    Some(match pane {
        "displays" => "com.apple.Displays-Settings.extension",
        "sound" => "com.apple.Sound-Settings.extension",
        "bluetooth" => "com.apple.BluetoothSettings",
        "wifi" => "com.apple.wifi-settings-extension",
        "network" => "com.apple.Network-Settings.extension",
        "appearance" => "com.apple.Appearance-Settings.extension",
        "desktop_dock" => "com.apple.Desktop-Settings.extension",
        "wallpaper" => "com.apple.Wallpaper-Settings.extension",
        "keyboard" => "com.apple.Keyboard-Settings.extension",
        "mouse" => "com.apple.Mouse-Settings.extension",
        "trackpad" => "com.apple.Trackpad-Settings.extension",
        "battery" => "com.apple.Battery-Settings.extension",
        "notifications" => "com.apple.Notifications-Settings.extension",
        "focus" => "com.apple.Focus-Settings.extension",
        "about" => "com.apple.SystemProfiler.AboutExtension",
        "software_update" => "com.apple.Software-Update-Settings.extension",
        "date_time" => "com.apple.Date-Time-Settings.extension",
        "language_region" => "com.apple.Localization-Settings.extension",
        "accessibility" => "com.apple.Accessibility-Settings.extension",
        "privacy_security" => "com.apple.settings.PrivacySecurity.extension",
        "users_groups" => "com.apple.Users-Groups-Settings.extension",
        "lock_screen" => "com.apple.Lock-Screen-Settings.extension",
        "screen_time" => "com.apple.Screen-Time-Settings.extension",
        "sharing" => "com.apple.Sharing-Settings.extension",
        "printers" => "com.apple.Print-Scan-Settings.extension",
        "menu_bar" => "com.apple.ControlCenter-Settings.extension",
        "siri" => "com.apple.Siri-Settings.extension",
        "storage" => "com.apple.settings.Storage",
        "login_items" => "com.apple.LoginItems-Settings.extension",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_pane_has_an_id() {
        for pane in mydive_core::action::SETTINGS_PANES {
            assert!(super::pane_id(pane).is_some(), "{pane}");
        }
    }
}
