//! Whether a new file name was meant for another file of the same folder.
//!
//! A model that selects a row and types its new name in one step sees which file it selected only
//! afterwards. With thirty songs to rename it took the wrong row about once in ten, and wrote one
//! song's name on another (2026-12-28, experiments section 76).

use std::collections::BTreeSet;

/// The words of a name without its extension, lowercased: what stays when a name is tidied up.
fn words(name: &str) -> BTreeSet<String> {
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains(' ') && ext.len() <= 8 => stem,
        _ => name,
    };
    stem.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn numbers(words: &BTreeSet<String>) -> BTreeSet<&String> {
    words
        .iter()
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()))
        .collect()
}

/// The file of the folder that `new` describes better than `old`, the one being renamed: more of
/// the new name's words, and most of that file's own. Names that differ by their numbers are a
/// series (`report 1`, `report 2`), where the likeness means nothing.
pub fn meant_for<'a>(old: &str, new: &str, others: &'a [String]) -> Option<&'a str> {
    let new = words(new);
    let shared = |other: &BTreeSet<String>| new.intersection(other).count();
    let own = shared(&words(old));
    others
        .iter()
        .filter_map(|name| {
            let other = words(name);
            let n = shared(&other);
            let (a, b) = (numbers(&new), numbers(&other));
            let series = !a.is_empty() && !b.is_empty() && a.is_disjoint(&b);
            (n > own && 2 * n > other.len() && !series).then_some((n, name.as_str()))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> Vec<String> {
        [
            "Ghiaccio - Lume (Soul Remix) - Lab Uno.mp3",
            "Iride \u{2013} Instrumental Cover Mix ( Sette Moli).mp3",
            "Tramvai - Nocciola (Motown Cover) - Bianco N.mp3",
            "Tramvai - Ombrello (Motown Cover).mp3",
            "SETTE MOLI \u{2013} LABIRINTO (DISCO FUNK COVER) #cover #funk.mp3",
        ]
        .map(String::from)
        .to_vec()
    }

    fn check(old: usize, new: &str) -> Option<String> {
        let mut others = folder();
        let old = others.remove(old);
        meant_for(&old, new, &others).map(String::from)
    }

    #[test]
    fn a_name_for_another_file_is_found() {
        assert_eq!(
            check(0, "Iride - Instrumental Cover Mix (Sette Moli).mp3").unwrap(),
            folder()[1]
        );
        // Same artist, same version: only the title tells them apart.
        assert_eq!(
            check(3, "Nocciola - Motown Cover (Tramvai) - Bianco N.mp3").unwrap(),
            folder()[2]
        );
    }

    #[test]
    fn tidying_up_the_right_file_passes() {
        for (i, new) in [
            "Ghiaccio - Soul Remix (Lume).mp3",
            "Iride - Instrumental Cover Mix (Sette Moli).mp3",
            "Nocciola - Motown Cover (Tramvai).mp3",
            "Ombrello - Motown Cover (Tramvai).mp3",
            "Labirinto - Disco Funk Cover (Sette Moli).mp3",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(check(i, new), None, "{new}");
        }
    }

    #[test]
    fn a_new_name_with_nothing_in_common_passes() {
        let done = ["rossi-456.txt", "report 1.txt", "doc-02.txt"].map(String::from);
        for new in ["rossi-123.txt", "report 2.txt", "bianchi.txt"] {
            assert_eq!(meant_for("doc-01.txt", new, &done), None, "{new}");
        }
    }
}
