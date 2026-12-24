//! Who runs myDive, asked to the kernel: never a name a process gives itself.

/// The executables from `pid` up to launchd, nearest first, from the kernel: the path of each
/// process's executable image and its parent's pid. Never argv[0], which a process chooses (`ps`
/// shows it as `comm`), so a program cannot pass for Terminal or Claude.
pub fn ancestors(pid: i32) -> Vec<String> {
    let mut chain = Vec::new();
    let mut pid = pid;
    while pid > 1 && chain.len() < 64 {
        let Some(path) = exe_of(pid) else { break };
        chain.push(path);
        let Some(ppid) = parent_of(pid) else { break };
        pid = ppid;
    }
    chain
}

/// The path of a process's executable, from the kernel.
pub fn exe_of(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as large as the size passed.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok()
}

fn parent_of(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: info is a proc_bsdinfo of the size passed.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info.pbi_ppid as i32)
}

/// The .app bundles in a chain of executables, nearest first: "/Applications/Claude.app" for
/// ".../Claude.app/Contents/Frameworks/Claude Helper.app/...".
pub fn apps_in(chain: &[String]) -> Vec<String> {
    let mut apps: Vec<String> = chain
        .iter()
        .filter_map(|c| c.find(".app/").map(|i| c[..i + 4].to_string()))
        .collect();
    apps.dedup();
    apps
}

/// The apps myDive runs inside, and its own executable when it is not in a bundle (development
/// builds).
pub fn own_hosts() -> Vec<String> {
    let mut apps = apps_in(&ancestors(std::process::id() as i32));
    if let Ok(exe) = std::env::current_exe() {
        let exe = exe.to_string_lossy().into_owned();
        if !exe.contains(".app/") {
            apps.push(exe);
        }
    }
    apps.dedup();
    apps
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn the_chain_comes_from_the_kernel_not_argv0() {
        // A child that names itself Terminal: its chain shows the real executable.
        let mut child = Command::new("/bin/bash")
            .args([
                "-c",
                "exec -a /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal /bin/sleep 5",
            ])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let chain = ancestors(child.id() as i32);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(chain.first().map(String::as_str), Some("/bin/sleep"));
        let me = std::env::current_exe().unwrap();
        assert_eq!(chain.get(1), Some(&me.to_string_lossy().into_owned()));
        assert!(apps_in(&chain[..2]).is_empty());
    }
}
