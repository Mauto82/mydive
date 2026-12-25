//! The apps that stay out of what the model sees: myDive, the apps running it, and those the user
//! hides.

use std::sync::OnceLock;

use mydive_core::platform::bundle_name;

use super::{apps, processes::own_hosts};

#[derive(Default)]
pub struct KeptOut {
    /// The apps running myDive, read once: the parent processes do not change during a run.
    hosts: OnceLock<Vec<String>>,
    /// Programs the user keeps out of every screenshot (file names, lowercase).
    hidden: Vec<String>,
}

impl KeptOut {
    /// By the name the app shows, whose program can have another one, and by program.
    pub fn hide(&mut self, names: &[String]) {
        self.hidden = names
            .iter()
            .flat_map(|n| {
                let file = bundle_name(n);
                let file = match file.strip_suffix(".exe") {
                    Some(_) => file,
                    None => format!("{file}.exe"),
                };
                [Some(file), apps::find(n).map(|a| bundle_name(&a.exe))]
            })
            .flatten()
            .collect();
    }

    /// The programs running myDive, plus `extra`.
    pub fn add_hosts(&self, extra: &[String]) {
        let mut hosts = own_hosts();
        hosts.extend(extra.iter().cloned());
        let _ = self.hosts.set(hosts);
    }

    pub fn hosts(&self) -> &[String] {
        self.hosts.get_or_init(own_hosts)
    }

    pub fn covers(&self, exe: &str) -> bool {
        self.hidden.contains(&bundle_name(exe))
            || self.hosts().iter().any(|h| h.eq_ignore_ascii_case(exe))
    }
}
