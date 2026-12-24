//! The program behind a packaged app (Calculator, Settings, Windows Terminal), from the manifest
//! in its package.

#![cfg_attr(not(windows), allow(dead_code))]

use regex::Regex;

/// The Executable of the application `id` in an AppxManifest.xml: "Notepad\\Notepad.exe".
pub fn executable(xml: &str, id: &str) -> Option<String> {
    let tag = Regex::new(r"(?s)<Application\s[^>]*>").ok()?;
    tag.find_iter(xml)
        .map(|m| m.as_str())
        .find(|t| attribute(t, "Id").is_some_and(|i| i.eq_ignore_ascii_case(id)))
        .and_then(|t| attribute(t, "Executable"))
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let re = Regex::new(&format!(r#"\s{name}\s*=\s*["']([^"']*)["']"#)).ok()?;
    Some(re.captures(tag)?[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::executable;

    #[test]
    fn each_application_has_its_own_program() {
        let xml = r#"<Package><Applications>
            <Application Id="App" Executable="WindowsTerminal.exe" EntryPoint="x">
              <uap:VisualElements AppListEntry="default" Id="no"/></Application>
            <Application
                Executable='Tool\Other.exe' Id='Other'></Application>
            <Application Id="Web" StartPage="https://example.com"/>
          </Applications></Package>"#;
        assert_eq!(
            executable(xml, "app").as_deref(),
            Some("WindowsTerminal.exe")
        );
        assert_eq!(executable(xml, "Other").as_deref(), Some("Tool\\Other.exe"));
        assert_eq!(executable(xml, "Web"), None);
        assert_eq!(executable(xml, "no"), None);
    }
}
