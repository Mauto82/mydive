//! What the pages and the app must agree on, checked from their sources: a command that is moved,
//! renamed or left out of the list fails only when a page calls it, and an event nobody sends
//! fails never.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type Commands = BTreeMap<String, BTreeSet<String>>;

fn sources(dir: &str, ext: &str) -> Vec<String> {
    fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, ext, out);
            } else if p.extension().is_some_and(|x| x == ext) && !p.ends_with("pages.rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(dir),
        ext,
        &mut files,
    );
    files
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect()
}

/// The texts between `open` and the first `close` after it.
fn between<'a>(text: &'a str, open: &'a str, close: &'a str) -> impl Iterator<Item = &'a str> {
    text.split(open)
        .skip(1)
        .filter_map(move |s| Some(s.split_once(close)?.0))
}

/// Splits at the commas that are not inside brackets.
fn items(list: &str) -> Vec<String> {
    let (mut depth, mut out) = (0, vec![String::new()]);
    for c in list.chars() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            out.push(String::new());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out.retain(|s| !s.trim().is_empty());
    out
}

fn name_of(item: &str) -> String {
    item.split(':').next().unwrap().trim().to_string()
}

/// Tauri takes `dataDir` from a page for `data_dir` here.
fn camel(name: &str) -> String {
    let mut parts = name.split('_');
    let first = parts.next().unwrap().to_string();
    parts.fold(first, |all, p| all + &p[..1].to_uppercase() + &p[1..])
}

/// `invoke<T>("name", { a, b: c })`
fn called() -> Commands {
    let mut out = Commands::new();
    for ts in sources("../src", "ts") {
        for call in ts.split("invoke<").skip(1) {
            let (_, rest) = call.split_once("(\"").unwrap();
            let (name, rest) = rest.split_once('"').unwrap();
            let args = match rest.strip_prefix(", {") {
                Some(r) => items(r.split_once('}').unwrap().0),
                None => vec![],
            };
            out.insert(name.into(), args.iter().map(|a| name_of(a)).collect());
        }
    }
    out
}

/// `#[tauri::command] fn name(app: AppHandle, a: String)`, without what Tauri itself passes.
fn written() -> Commands {
    let mut out = Commands::new();
    for rs in sources("src", "rs") {
        for f in rs.split("#[tauri::command]").skip(1) {
            let (_, f) = f.split_once("fn ").unwrap();
            let (name, rest) = f.split_once('(').unwrap();
            let params = items(rest.split_once(") ").unwrap().0);
            let own = params
                .iter()
                .filter(|p| !p.contains("AppHandle") && !p.contains("State<"));
            let own = own.map(|p| camel(&name_of(p))).collect();
            assert_eq!(out.insert(name.into(), own), None, "{name} written twice");
        }
    }
    out
}

fn registered() -> BTreeSet<String> {
    let lib = include_str!("lib.rs");
    let list = between(lib, "generate_handler![", "]").next().unwrap();
    let names = items(list);
    let names = names.iter().map(|n| n.trim().rsplit("::").next().unwrap());
    names.map(str::to_string).collect()
}

#[test]
fn every_command_a_page_calls_is_there_with_its_arguments() {
    let (called, written) = (called(), written());
    assert!(called.len() > 30, "{called:?}");
    assert_eq!(called, written);
    let names: BTreeSet<_> = written.into_keys().collect();
    assert_eq!(registered(), names);
}

#[test]
fn every_event_has_who_sends_it_and_who_hears_it() {
    let mut sent = BTreeSet::new();
    for rs in sources("src", "rs") {
        for call in rs.split(".emit(").skip(1) {
            let name = call.trim_start().strip_prefix('"').unwrap();
            sent.insert(name.split_once('"').unwrap().0.to_string());
        }
    }
    let mut heard = BTreeSet::new();
    for ts in sources("../src", "ts") {
        for call in ts.split("listen").skip(1) {
            // listen("name", listen<T>("name", and not addEventListener or a word in a comment.
            let args = match call.strip_prefix('<') {
                Some(typed) => typed.split_once(">(").map(|(_, a)| a),
                None => call.strip_prefix('('),
            };
            let name = args.and_then(|a| a.strip_prefix('"'));
            if let Some((name, _)) = name.and_then(|n| n.split_once('"')) {
                heard.insert(name.to_string());
            }
        }
    }
    assert!(sent.len() > 8, "{sent:?}");
    assert_eq!(sent, heard);
}
