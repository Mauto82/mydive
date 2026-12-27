//! Keeping the display on during a long run, and whether the screen is locked.

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: CFStringRef,
        level: u32,
        name: CFStringRef,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}

/// While this lives the display does not go to sleep by itself, nor the Mac with it: the screen
/// would lock and the run could not see it. The user can still lock it or close the lid.
pub struct KeepAwake(u32);

impl KeepAwake {
    pub fn new() -> Option<Self> {
        const ON: u32 = 255;
        let kind = CFString::from_static_string("PreventUserIdleDisplaySleep");
        let name = CFString::from_static_string("myDive is working on a task");
        let mut id = 0;
        let r = unsafe {
            IOPMAssertionCreateWithName(
                kind.as_concrete_TypeRef(),
                ON,
                name.as_concrete_TypeRef(),
                &mut id,
            )
        };
        (r == 0).then_some(Self(id))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

pub fn locked() -> bool {
    let session = unsafe { CGSessionCopyCurrentDictionary() };
    if session.is_null() {
        return false;
    }
    let session: CFDictionary<CFString, CFType> =
        unsafe { CFDictionary::wrap_under_create_rule(session) };
    // Only there while it is locked.
    session
        .find(CFString::from_static_string("CGSSessionScreenIsLocked"))
        .and_then(|v| v.downcast::<CFBoolean>())
        .is_some_and(bool::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS's own list of who keeps the display on.
    fn assertions() -> String {
        let out = std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "assertions"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn the_display_is_kept_on_only_while_asked() {
        let mine = format!("pid {}(", std::process::id());
        let held = || assertions().lines().any(|l| l.contains(&mine));
        assert!(!held());
        let awake = KeepAwake::new().expect("an assertion");
        assert!(held(), "{}", assertions());
        drop(awake);
        assert!(!held());
    }
}
