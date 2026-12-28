//! The apps that stay out of what the model sees: myDive, the apps running it, and those the user
//! hides.

use std::sync::OnceLock;

use mydive_core::platform::bundle_name;

use super::apps;
use crate::os::MYDIVE;

#[derive(Default)]
pub struct KeptOut {
    /// The apps running myDive, read once: the parent processes do not change during a run.
    hosts: OnceLock<Vec<String>>,
    /// Apps the user keeps out of every screenshot (file names, lowercase).
    hidden: Vec<String>,
}

impl KeptOut {
    /// By the name the menus show, by the name of the `.desktop` file and by the program.
    pub fn hide(&mut self, names: &[String]) {
        self.hidden = names
            .iter()
            .flat_map(|n| {
                let file = bundle_name(n);
                [
                    Some(format!("{}.desktop", file.trim_end_matches(".desktop"))),
                    Some(file),
                    apps::find(n).map(|a| bundle_name(&a.identity())),
                ]
            })
            .flatten()
            .collect();
    }

    /// The apps running myDive, plus `extra`.
    pub fn add_hosts(&self, extra: &[String]) {
        let mut hosts = apps::own_hosts();
        hosts.extend(extra.iter().cloned());
        let _ = self.hosts.set(hosts);
    }

    pub fn hosts(&self) -> &[String] {
        self.hosts.get_or_init(apps::own_hosts)
    }

    /// Also the question to the user, a window of zenity's: another client on the same desktop has
    /// no business with it.
    pub fn covers(&self, app: &str) -> bool {
        let name = bundle_name(app);
        name == MYDIVE || self.hidden.contains(&name) || self.hosts().iter().any(|h| h == app)
    }
}
