//! The named pipe Claude's relay reaches the app through: its name, who may open it, and which
//! process is at the other end. Reading and writing it is the app's (wire.rs).

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenIntegrityLevel, TokenUser,
};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{HSTRING, PWSTR};

/// A handle closed when it is no longer needed.
struct Open(HANDLE);

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// What the kernel says of a process: whose it is, and how much it is trusted (a program run as
/// administrator more than the others). Both as Windows writes them, S-1-…
struct Identity {
    user: String,
    level: String,
}

fn identity(pid: u32) -> windows::core::Result<Identity> {
    let process = Open(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?);
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) }?;
    let token = Open(token);
    Ok(Identity {
        user: sid(&token, TokenUser)?,
        level: sid(&token, TokenIntegrityLevel)?,
    })
}

/// The SID in one of the two token classes that begin with a SID_AND_ATTRIBUTES.
fn sid(token: &Open, what: TOKEN_INFORMATION_CLASS) -> windows::core::Result<String> {
    // Of u64, for the alignment of the structure in it; the largest SID takes 68 bytes.
    let mut buf = [0u64; 32];
    let size = size_of_val(&buf) as u32;
    let mut len = 0;
    unsafe { GetTokenInformation(token.0, what, Some(buf.as_mut_ptr().cast()), size, &mut len) }?;
    // SAFETY: Windows filled buf with a TOKEN_USER or a TOKEN_MANDATORY_LABEL, which are this.
    let found = unsafe { &*buf.as_ptr().cast::<SID_AND_ATTRIBUTES>() };
    let mut text = PWSTR::null();
    unsafe { ConvertSidToStringSidW(found.Sid, &mut text) }?;
    let out = unsafe { text.to_string() };
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    Ok(out?)
}

/// The pipe's name, the same for the app and the relay: this user's, in this session. From the
/// kernel and not from the environment, which Claude chooses for the relay.
pub fn pipe_name() -> io::Result<String> {
    let me = std::process::id();
    let mut session = 0;
    unsafe { ProcessIdToSessionId(me, &mut session) }?;
    let user = identity(me)?.user;
    Ok(format!(r"\\.\pipe\org.mydive.desktop-{user}-{session}"))
}

/// Who may open the pipe: this user, from programs trusted as much as this one or more.
pub struct PipeAccess(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is only read once it is made.
unsafe impl Send for PipeAccess {}
unsafe impl Sync for PipeAccess {}

impl PipeAccess {
    pub fn mine() -> io::Result<Self> {
        let Identity { user, level } = identity(std::process::id())?;
        let rules = format!("D:P(A;;GA;;;{user})S:(ML;;NWNR;;;{level})");
        let mut made = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(rules),
                SDDL_REVISION_1,
                &mut made,
                None,
            )
        }?;
        Ok(Self(made))
    }

    /// Runs `make` with a pointer to the SECURITY_ATTRIBUTES a pipe is made with.
    pub fn with<T>(&self, make: impl FnOnce(*mut c_void) -> T) -> T {
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        };
        make((&raw mut attrs).cast())
    }
}

impl Drop for PipeAccess {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// The process that opened this end's pipe; none when it is another user's.
pub fn pipe_client(pipe: *mut c_void) -> Option<u32> {
    let mut pid = 0;
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe), &mut pid) }.ok()?;
    of_this_user(pid)
}

/// The process that serves the pipe opened here; none when it is another user's, who can make a
/// pipe of any name.
pub fn pipe_server(pipe: *mut c_void) -> Option<u32> {
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe), &mut pid) }.ok()?;
    of_this_user(pid)
}

fn of_this_user(pid: u32) -> Option<u32> {
    let me = identity(std::process::id()).ok()?;
    (identity(pid).ok()?.user == me.user).then_some(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_this_user_s_in_this_session() {
        let name = pipe_name().unwrap();
        assert!(
            name.starts_with(r"\\.\pipe\org.mydive.desktop-S-1-5-"),
            "{name}"
        );
        assert_eq!(name, pipe_name().unwrap());
    }

    #[test]
    fn a_process_of_the_system_is_not_this_user_s() {
        let me = std::process::id();
        assert_eq!(of_this_user(me), Some(me));
        // 4 is the kernel's own process.
        assert_eq!(of_this_user(4), None);
    }

    #[test]
    fn the_rules_are_ones_windows_takes() {
        assert!(PipeAccess::mine().unwrap().with(|p| !p.is_null()));
    }
}
