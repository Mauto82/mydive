//! Where Windows keeps the apps it installs as packages (Windows Terminal, the Claude app).

/// A program's path without what changes at every update of its package: the folder
/// `Claude_1.2.3.0_x64__pzs8sxrjxfjjc` becomes `Claude_pzs8sxrjxfjjc`, the package's name and its
/// publisher's. Only under the system's own folder, where no program of the user can write.
/// `system_drive` is "C:"; any other path is as it was.
pub fn lasting_path(path: &str, system_drive: &str) -> String {
    let folder = format!("{system_drive}\\Program Files\\WindowsApps\\");
    let same = path
        .get(..folder.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(&folder));
    let lasting = || {
        let (package, file) = path[folder.len()..].split_once('\\')?;
        // Name_Version_Architecture_Resource_Publisher; none of the five has an underscore in it.
        let parts: Vec<&str> = package.split('_').collect();
        let [name, _, _, _, publisher] = parts[..] else {
            return None;
        };
        Some(format!("{folder}{name}_{publisher}\\{file}"))
    };
    same.then(lasting)
        .flatten()
        .unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_keeps_the_path() {
        let at = |v: &str| {
            format!(r"C:\Program Files\WindowsApps\Claude_{v}_x64__pzs8sxrjxfjjc\app\Claude.exe")
        };
        let lasting = lasting_path(&at("1.2.3.0"), "C:");
        assert_eq!(
            lasting,
            r"C:\Program Files\WindowsApps\Claude_pzs8sxrjxfjjc\app\Claude.exe"
        );
        assert_eq!(lasting_path(&at("1.10.0.0"), "C:"), lasting);
    }

    #[test]
    fn elsewhere_a_folder_that_looks_like_a_package_is_only_a_folder() {
        for path in [
            r"D:\Program Files\WindowsApps\Claude_1.2.3.0_x64__pzs8sxrjxfjjc\app\Claude.exe",
            r"C:\Users\me\WindowsApps\Claude_1.2.3.0_x64__pzs8sxrjxfjjc\app\Claude.exe",
            r"C:\Program Files\WindowsApps\Claude.exe",
            r"C:\Users\me\.local\bin\claude.exe",
            "è",
            "",
        ] {
            assert_eq!(lasting_path(path, "C:"), path);
        }
    }
}
