//! The settings pages by the names the model knows, and the address Windows opens each one by.

/// Name and `ms-settings:` page.
pub const PAGES: [(&str, &str); 27] = [
    ("display", "display"),
    ("night_light", "nightlight"),
    ("sound", "sound"),
    ("notifications", "notifications"),
    ("power", "powersleep"),
    ("storage", "storagesense"),
    ("about", "about"),
    ("bluetooth", "bluetooth"),
    ("printers", "printers"),
    ("mouse", "mousetouchpad"),
    ("touchpad", "devices-touchpad"),
    ("keyboard", "typing"),
    ("network", "network-status"),
    ("wifi", "network-wifi"),
    ("background", "personalization-background"),
    ("colors", "colors"),
    ("lock_screen", "lockscreen"),
    ("taskbar", "taskbar"),
    ("installed_apps", "appsfeatures"),
    ("default_apps", "defaultapps"),
    ("startup_apps", "startupapps"),
    ("accounts", "yourinfo"),
    ("date_time", "dateandtime"),
    ("language_region", "regionlanguage"),
    ("accessibility", "easeofaccess"),
    ("privacy", "privacy"),
    ("windows_update", "windowsupdate"),
];

const fn names() -> [&'static str; PAGES.len()] {
    let mut out = [""; PAGES.len()];
    let mut i = 0;
    while i < PAGES.len() {
        out[i] = PAGES[i].0;
        i += 1;
    }
    out
}

pub const NAMES: [&str; PAGES.len()] = names();

#[cfg_attr(not(windows), allow(dead_code))]
pub fn address(pane: &str) -> Option<String> {
    let (_, page) = PAGES.iter().find(|(name, _)| *name == pane)?;
    Some(format!("ms-settings:{page}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_one_page() {
        for name in NAMES {
            assert!(address(name).unwrap().len() > "ms-settings:".len());
            assert_eq!(NAMES.iter().filter(|n| **n == name).count(), 1, "{name}");
        }
        assert_eq!(address("displays"), None);
    }
}
