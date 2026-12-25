//! The named pipe Claude's relay reaches the app through: its name, who may open it, and which
//! process is at the other end. Reading and writing it is the app's (wire.rs).

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    ACL, GetAce, GetTokenInformation, LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES,
    SYSTEM_MANDATORY_LABEL_ACE, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenIntegrityLevel,
    TokenUser,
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

impl Identity {
    /// The number at the end of the level: 8192 for most programs, 12288 for an administrator's.
    fn trust(&self) -> Option<u32> {
        self.level.strip_prefix("S-1-16-")?.parse().ok()
    }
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
    written(unsafe { &*buf.as_ptr().cast::<SID_AND_ATTRIBUTES>() }.Sid)
}

/// A SID as Windows writes it.
fn written(sid: PSID) -> windows::core::Result<String> {
    let mut text = PWSTR::null();
    unsafe { ConvertSidToStringSidW(sid, &mut text) }?;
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
        // Its owner is written too: an administrator's things belong to all of them otherwise.
        Self::of(&format!(
            "O:{user}D:P(A;;GRGW;;;{user})S:(ML;;NWNR;;;{level})"
        ))
    }

    fn of(rules: &str) -> io::Result<Self> {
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

/// Whether the pipe opened here was made by this user, from a program trusted as much as this one
/// or more: anyone can make a pipe of any name, and wait for this program to speak in it. It is the
/// pipe that says so (nobody can give it another owner than himself, nor more trust than he has),
/// not the process that made it, which may have ended and left its number to another.
pub fn pipe_is_mine(pipe: *mut c_void) -> bool {
    let made_by = || -> windows::core::Result<Option<Identity>> {
        let (mut owner, mut labels, mut all) = (
            PSID::default(),
            std::ptr::null_mut::<ACL>(),
            PSECURITY_DESCRIPTOR::default(),
        );
        unsafe {
            GetSecurityInfo(
                HANDLE(pipe),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                Some(&mut labels),
                Some(&mut all),
            )
        }
        .ok()?;
        // Owner and labels are inside it.
        let _all = PipeAccess(all);
        let user = written(owner)?;
        // A pipe with no label says nothing of who made it.
        if labels.is_null() || unsafe { (*labels).AceCount } == 0 {
            return Ok(None);
        }
        let mut label = std::ptr::null_mut();
        unsafe { GetAce(labels, 0, &mut label) }?;
        // SAFETY: only a mandatory label is asked for, and its SID begins at SidStart.
        let sid = unsafe { &raw mut (*label.cast::<SYSTEM_MANDATORY_LABEL_ACE>()).SidStart };
        let level = written(PSID(sid.cast()))?;
        Ok(Some(Identity { user, level }))
    };
    let (Ok(Some(maker)), Ok(me)) = (made_by(), identity(std::process::id())) else {
        return false;
    };
    maker.user == me.user && maker.trust() >= me.trust() && me.trust().is_some()
}

/// The process that opened this end's pipe; none when it is another user's.
pub fn pipe_client(pipe: *mut c_void) -> Option<u32> {
    let mut pid = 0;
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe), &mut pid) }.ok()?;
    of_this_user(pid)
}

/// The process that serves the pipe opened here; none when it is another user's.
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

    /// A pipe made with these rules, opened from the other end.
    fn mine_when(rules: &str) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!(r"\\.\pipe\mydive-owner-{}-{n}", std::process::id());
        let made = PipeAccess::of(rules).unwrap().with(|attrs| unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name.as_str()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE,
                1,
                64,
                64,
                0,
                Some(attrs.cast_const().cast()),
            )
        });
        assert!(
            !made.is_invalid(),
            "{rules}: {}",
            io::Error::last_os_error()
        );
        let _made = Open(made);
        let other = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        pipe_is_mine(other.as_raw_handle())
    }

    #[test]
    fn only_a_pipe_of_this_user_trusted_as_much_is_his() {
        let Identity { user, level } = identity(std::process::id()).unwrap();
        let access = format!("O:{user}D:(A;;GA;;;{user})");
        assert!(mine_when(&format!("{access}S:(ML;;NWNR;;;{level})")));
        assert!(
            !mine_when(&format!("{access}S:(ML;;NW;;;LW)")),
            "less trusted"
        );
        // What an administrator makes without saying whose it is.
        if level == "S-1-16-12288" {
            let theirs = format!("O:BAD:(A;;GA;;;{user})S:(ML;;NWNR;;;{level})");
            assert!(!mine_when(&theirs), "another's");
        }
    }
}
