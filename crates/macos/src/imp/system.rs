//! The Mac itself: its language and version.

/// The user's first preferred language, as macOS lists them ("it-IT", "en"); empty if none.
pub fn preferred_language() -> String {
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .map(|l| l.to_string())
        .unwrap_or_default()
}

/// The major macOS version (26 for macOS 26).
pub fn os_major() -> u32 {
    objc2_foundation::NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion as u32
}
