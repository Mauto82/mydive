//! The apps that stay out of what the model sees: myDive, the apps running it, and those the user
//! hides.

use std::sync::OnceLock;

use mydive_core::platform::bundle_name;

use super::processes::own_hosts;

#[derive(Default)]
pub struct KeptOut {
    /// The apps running myDive, read once: the parent processes do not change during a run.
    hosts: OnceLock<Vec<String>>,
    /// Apps the user keeps out of every screenshot (bundle names, lowercase, with .app).
    hidden: Vec<String>,
}

impl KeptOut {
    pub fn hide(&mut self, apps: &[String]) {
        self.hidden = apps
            .iter()
            .map(|a| {
                let name = a.trim_end_matches('/').rsplit('/').next().unwrap_or(a);
                let name = name.to_lowercase();
                if name.ends_with(".app") {
                    name
                } else {
                    format!("{name}.app")
                }
            })
            .collect();
    }

    /// The apps running myDive, plus `extra`.
    pub fn add_hosts(&self, extra: &[String]) {
        let mut hosts = own_hosts();
        hosts.extend(extra.iter().cloned());
        hosts.dedup();
        let _ = self.hosts.set(hosts);
    }

    pub fn hosts(&self) -> &[String] {
        self.hosts.get_or_init(own_hosts)
    }

    /// Whether the windows of this process, whose app is at `path`, stay out of sight.
    pub fn covers(&self, pid: i32, path: Option<&str>) -> bool {
        pid == std::process::id() as i32
            || path.is_some_and(|p| {
                self.hosts().iter().any(|h| h.trim_end_matches('/') == p)
                    || self.hidden.contains(&bundle_name(p))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_apps_are_matched_by_bundle_name() {
        let mut p = KeptOut::default();
        p.hide(&[
            "1Password".into(),
            "Messages.app".into(),
            "/Applications/Foo Bar.app/".into(),
        ]);
        assert_eq!(p.hidden, ["1password.app", "messages.app", "foo bar.app"]);
    }

    #[test]
    fn hosts_hidden_apps_and_mydive_itself_are_kept_out() {
        let mut out = KeptOut::default();
        out.hide(&["Messages".into()]);
        out.add_hosts(&["/Applications/Chat.app/".into()]);
        let covers = |p: &str| out.covers(-7, Some(p));
        assert!(covers("/Applications/Chat.app"));
        // Hidden apps wherever they are, hosts only at their own path.
        assert!(covers("/System/Applications/Messages.app"));
        assert!(!covers("/Users/x/Chat.app"));
        assert!(!covers("/Applications/Notes.app"));
        assert!(out.covers(std::process::id() as i32, None));
        assert!(!out.covers(-7, None));
        // The apps running myDive are there with the added ones.
        assert!(out.hosts().len() > 1);
    }
}
