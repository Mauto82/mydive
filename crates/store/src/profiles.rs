//! Profiles: the user's own instructions for the model (how they work, which apps and places they
//! use, a company's procedures for one kind of operator). One Markdown file each, in the
//! `profiles` folder next to the database, so a profile can be copied, mailed or handed out by
//! IT and imported on another Mac. Written by people, never by the model.
//!
//! ```text
//! ---
//! name: Call center
//! ---
//! Calls come in through the Phone app...
//! ```
//!
//! A file without the header is a profile too: its name is the file name.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub use mydive_core::prompts::INSTRUCTIONS_MAX;

const NAME_MAX: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub instructions: String,
}

/// A profile as the settings list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileEntry {
    /// The file in the profiles folder, e.g. `call-center.md`: the profile's id.
    pub file: String,
    pub name: String,
}

impl Profile {
    /// Reads a profile file; `fallback_name` names one without a header.
    pub fn parse(text: &str, fallback_name: &str) -> Profile {
        let text = text
            .strip_prefix('\u{feff}')
            .unwrap_or(text)
            .replace("\r\n", "\n");
        let mut name = None;
        let mut body = text.as_str();
        if let Some(rest) = text.strip_prefix("---\n")
            && let Some(end) = rest.find("\n---")
        {
            for line in rest[..end].lines() {
                if let Some(v) = line.strip_prefix("name:") {
                    name = Some(v.trim().trim_matches('"').to_string());
                }
            }
            body = rest[end + 4..].trim_start_matches('-');
        }
        Profile {
            name: clean_name(name.as_deref().unwrap_or(fallback_name)),
            instructions: body.trim().to_string(),
        }
    }

    pub fn to_text(&self) -> String {
        format!(
            "---\nname: {}\n---\n\n{}\n",
            clean_name(&self.name),
            self.instructions.trim()
        )
    }
}

/// One line, trimmed, at most 80 characters, never empty.
fn clean_name(name: &str) -> String {
    let one: String = name
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(NAME_MAX)
        .collect();
    if one.is_empty() {
        "Profile".into()
    } else {
        one
    }
}

/// A file name from a profile name: lowercase ASCII letters, digits and dashes.
fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(|c| c.to_lowercase()) {
        let c = match c {
            'à' | 'á' | 'â' | 'ä' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').chars().take(40).collect::<String>();
    if s.is_empty() { "profile".into() } else { s }
}

/// Only names this module made: no folders, no dots but the extension. The page passes them
/// back, so a crafted one must not reach a file outside the profiles folder.
fn check_file(file: &str) -> Result<()> {
    let stem = file.strip_suffix(".md").unwrap_or("");
    if stem.is_empty()
        || !stem
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!("not a profile file: {file:?}");
    }
    Ok(())
}

pub struct Profiles {
    dir: PathBuf,
}

impl Profiles {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The profiles folder next to the app's database.
    pub fn app() -> Option<Self> {
        Some(Self::new(crate::app_db_path()?.parent()?.join("profiles")))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every profile, by name. Files that cannot be read are left out.
    pub fn list(&self) -> Result<Vec<ProfileEntry>> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Ok(Vec::new());
        };
        let mut out: Vec<ProfileEntry> = rd
            .flatten()
            .filter_map(|e| {
                let file = e.file_name().to_string_lossy().into_owned();
                check_file(&file).ok()?;
                let p = self.read(&file).ok()?;
                Some(ProfileEntry { file, name: p.name })
            })
            .collect();
        out.sort_by_key(|e| e.name.to_lowercase());
        Ok(out)
    }

    pub fn read(&self, file: &str) -> Result<Profile> {
        check_file(file)?;
        let path = self.dir.join(file);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Ok(Profile::parse(&text, file.trim_end_matches(".md")))
    }

    /// Saves over `file`, or as a new file named after the profile; returns the file.
    pub fn save(&self, file: Option<&str>, p: &Profile) -> Result<String> {
        let n = p.instructions.chars().count();
        if n > INSTRUCTIONS_MAX {
            bail!(
                "the instructions are {n} characters long, at most {INSTRUCTIONS_MAX}: every \
                 step of every task sends them to the model"
            );
        }
        let file = match file {
            Some(f) => {
                check_file(f)?;
                f.to_string()
            }
            None => self.free_file(&p.name),
        };
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join(&file), p.to_text())?;
        Ok(file)
    }

    pub fn delete(&self, file: &str) -> Result<()> {
        check_file(file)?;
        std::fs::remove_file(self.dir.join(file))?;
        Ok(())
    }

    /// A profile from another Mac: always a new file, never over an existing one.
    pub fn import(&self, text: &str, source_name: &str) -> Result<String> {
        let fallback = source_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(source_name)
            .trim_end_matches(".md")
            .trim_end_matches(".txt");
        let p = Profile::parse(text, fallback);
        if p.instructions.is_empty() {
            bail!("the file holds no instructions");
        }
        self.save(None, &p)
    }

    /// Copies a profile into `to_dir` (Downloads) under a name that is free there.
    pub fn export(&self, file: &str, to_dir: &Path) -> Result<PathBuf> {
        let p = self.read(file)?;
        let stem = format!("mydive-{}", slug(&p.name));
        let mut path = to_dir.join(format!("{stem}.md"));
        let mut n = 2;
        while path.exists() {
            path = to_dir.join(format!("{stem}-{n}.md"));
            n += 1;
        }
        std::fs::write(&path, p.to_text())?;
        Ok(path)
    }

    /// The active profile's instructions, if it exists and says anything.
    pub fn instructions(&self, file: Option<&str>) -> Option<String> {
        let p = self.read(file?).ok()?;
        Some(p.instructions).filter(|i| !i.trim().is_empty())
    }

    fn free_file(&self, name: &str) -> String {
        let stem = slug(name);
        let mut file = format!("{stem}.md");
        let mut n = 2;
        while self.dir.join(&file).exists() {
            file = format!("{stem}-{n}.md");
            n += 1;
        }
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_body_and_round_trip() {
        let p = Profile::parse(
            "---\nname: Call center\n---\n\nCalls come in through Phone.\n",
            "x",
        );
        assert_eq!(p.name, "Call center");
        assert_eq!(p.instructions, "Calls come in through Phone.");
        assert_eq!(Profile::parse(&p.to_text(), "y"), p);
        // No header: the file name names it, all of it is instructions.
        let bare = Profile::parse("Save in ~/Lavoro.\r\n", "lavoro");
        assert_eq!(
            (bare.name.as_str(), bare.instructions.as_str()),
            ("lavoro", "Save in ~/Lavoro.")
        );
    }

    #[test]
    fn save_import_export_and_bad_names() {
        let tmp = tempfile::tempdir().unwrap();
        let ps = Profiles::new(tmp.path().join("profiles"));
        let p = Profile {
            name: "Operatrice Città".into(),
            instructions: "Usa Note per i ticket.".into(),
        };
        let file = ps.save(None, &p).unwrap();
        assert_eq!(file, "operatrice-citta.md");
        // The same name again is a new file, and an import never overwrites.
        assert_eq!(ps.save(None, &p).unwrap(), "operatrice-citta-2.md");
        let imported = ps.import(&p.to_text(), "/tmp/whatever.md").unwrap();
        assert_eq!(imported, "operatrice-citta-3.md");
        assert_eq!(ps.list().unwrap().len(), 3);
        assert_eq!(
            ps.instructions(Some(&file)).as_deref(),
            Some("Usa Note per i ticket.")
        );
        let out = ps.export(&file, tmp.path()).unwrap();
        assert!(out.ends_with("mydive-operatrice-citta.md"));
        assert_eq!(
            Profile::parse(&std::fs::read_to_string(&out).unwrap(), "z"),
            p
        );

        for bad in ["../mydive.db", "a/b.md", ".md", "x.txt", "UP.md"] {
            assert!(ps.read(bad).is_err(), "{bad}");
            assert!(ps.save(Some(bad), &p).is_err(), "{bad}");
        }
        let long = Profile {
            name: "x".into(),
            instructions: "a".repeat(INSTRUCTIONS_MAX + 1),
        };
        assert!(ps.save(None, &long).is_err());
        assert!(ps.import("---\nname: empty\n---\n", "e.md").is_err());
    }
}
