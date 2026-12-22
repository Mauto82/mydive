//! The microphones the system has, read from CoreAudio in this process.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};

/// An input device, as CoreAudio lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub uid: String,
    pub name: String,
    /// The system uses this one now.
    pub default: bool,
}

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SYSTEM: u32 = 1;
const GLOBAL: u32 = code(b"glob");
const INPUT: u32 = code(b"inpt");
const DEVICES: u32 = code(b"dev#");
const DEFAULT_INPUT: u32 = code(b"dIn ");
const STREAMS: u32 = code(b"stm#");
const UID: u32 = code(b"uid ");
const NAME: u32 = code(b"lnam");

/// A list of object ids; empty when the object has none or does not answer.
fn ids(object: u32, selector: u32, scope: u32) -> Vec<u32> {
    let address = Address {
        selector,
        scope,
        element: 0,
    };
    let mut size = 0u32;
    // SAFETY: CoreAudio writes at most `size` bytes, the length of the buffer given to it.
    unsafe {
        if AudioObjectGetPropertyDataSize(object, &address, 0, null(), &mut size) != 0 {
            return Vec::new();
        }
        let mut found = vec![0u32; size as usize / 4];
        size = found.len() as u32 * 4;
        let data = found.as_mut_ptr().cast();
        if AudioObjectGetPropertyData(object, &address, 0, null(), &mut size, data) != 0 {
            return Vec::new();
        }
        found.truncate(size as usize / 4);
        found
    }
}

fn text(object: u32, selector: u32) -> String {
    let address = Address {
        selector,
        scope: GLOBAL,
        element: 0,
    };
    let mut value: CFStringRef = null_mut::<c_void>() as CFStringRef;
    let mut size = size_of::<CFStringRef>() as u32;
    // SAFETY: both properties are a CFString the caller releases.
    unsafe {
        let data = (&raw mut value).cast();
        if AudioObjectGetPropertyData(object, &address, 0, null(), &mut size, data) != 0
            || value.is_null()
        {
            return String::new();
        }
        CFString::wrap_under_create_rule(value).to_string()
    }
}

/// The devices with an input. Can block for as long as the audio service does.
pub fn audio_inputs() -> Vec<Input> {
    let default = ids(SYSTEM, DEFAULT_INPUT, GLOBAL).first().copied();
    ids(SYSTEM, DEVICES, GLOBAL)
        .into_iter()
        .filter(|id| !ids(*id, STREAMS, INPUT).is_empty())
        .map(|id| Input {
            uid: text(id, UID),
            name: text(id, NAME),
            default: Some(id) == default,
        })
        .filter(|i| !i.uid.is_empty())
        .collect()
}
