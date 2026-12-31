//! Tasks typed in the orb, with a model that is this test: a question answered no and yes, a note
//! written, the emergency stop, guide mode, the history.

use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use serde_json::json;

use crate::model::{Asked, Model};
use crate::{
    SETTINGS, notepad_open, orb_only_on_screen, picture, rect, start, visible, wait, window,
};

const RING: &str = "myDive guide";

/// Every picture the model got has something else where the user's screen had the orb: what is
/// behind it, not the grey a window that is kept out is painted with.
fn no_orb_in(asked: &[Asked], desk: &WindowsPlatform, orb: (i32, i32), name: &str) {
    let mut pictures = 0;
    for a in asked {
        let Some(img) = &a.picture else { continue };
        let folder = std::path::PathBuf::from(std::env::var("MYDIVE_DESKTOP_TEST").unwrap());
        img.save(folder.join(format!("model-{name}-{pictures}.png")))
            .unwrap();
        println!("  picture {pictures} of {name}");
        orb_only_on_screen(img, &a.screen, desk, orb);
        pictures += 1;
    }
    assert!(pictures > 0, "no picture");
}

#[test]
#[ignore = "takes over the desktop"]
fn a_question_answered_no_and_yes() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    // A note of another test would have it ask about saving.
    let _ = Command::new("taskkill")
        .args(["/f", "/im", "notepad.exe"])
        .status();
    wait("no Notepad", || (!notepad_open()).then_some(()));

    // Closing an app is asked about: a no leaves it there and ends the task.
    model.will([
        json!([{"name": "open_app", "app": "Notepad"}]),
        json!([{"name": "key", "text": "alt+f4"}]),
    ]);
    orb.run(at, "close the notes");
    let asks = orb.wait_for("Needs you");
    assert!(asks.contains("alt+f4") || asks.contains("f4"), "{asks}");
    picture(&desk, "question");
    orb.press("Deny");
    orb.wait_for("Paused. Stopped: not allowed");
    assert!(notepad_open(), "it was closed after a no");
    let asked = model.asked();
    assert!(
        asked[0].text.contains("close the notes"),
        "{}",
        asked[0].text
    );
    no_orb_in(&asked, &desk, at, "question");

    // A yes closes it.
    model.will([
        json!([{"name": "open_app", "app": "Notepad"}]),
        json!([{"name": "key", "text": "alt+f4"}]),
    ]);
    orb.run(at, "close the notes, really");
    orb.wait_for("Needs you");
    orb.answer("Allow");
    let end = orb.wait_for("Done");
    assert!(end.contains("It is all done"), "{end}");
    wait("Notepad closed", || (!notepad_open()).then_some(()));
}

#[test]
#[ignore = "takes over the desktop"]
fn a_note_is_written() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    // A task that writes: the keys go to the app and not to the orb they were typed in.
    let note = "a note from the orb";
    let write = || {
        model.will([
            json!([{"name": "open_app", "app": "Notepad"}]),
            json!([{"name": "key", "text": "ctrl+n"}, {"name": "type", "text": note}]),
        ]);
        orb.run(at, "write a note");
        // Both steps made: a "Done" read before could be the one of the first try.
        wait("the third answer", || (model.times() >= 3).then_some(()));
        orb.wait_for("Done");
        desk.focused_text().map(|(text, _)| text)
    };
    let mut written = write();
    // The new Notepad loses a character in about 8000 (experiments section 69): not twice.
    let lost_one = |w: &str| (0..note.len()).any(|i| [&note[..i], &note[i + 1..]].concat() == w);
    if written.as_deref().is_some_and(lost_one) {
        println!("  written again, it was {written:?}");
        written = write();
    }
    picture(&desk, "task-done");
    assert_eq!(written.as_deref(), Some(note));
    no_orb_in(&model.asked(), &desk, at, "task");
}

#[test]
#[ignore = "takes over the desktop"]
fn the_emergency_stop() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    // The emergency stop, in the middle of a task that would never end.
    model.never_ends(json!([{"name": "wait", "duration": 1}]));
    orb.run(at, "never end");
    wait("the third step", || (model.times() >= 3).then_some(()));
    let pressed = Instant::now();
    desk.key_combo(&["ctrl".into(), "option".into(), "esc".into()])
        .unwrap();
    let says = wait("the final word", || {
        let says = orb.says();
        (says.starts_with("Paused") && !says.contains("stopping")).then_some(says)
    });
    println!(
        "  stopped {} ms after the keys: {says}",
        pressed.elapsed().as_millis()
    );
    let then = model.times();
    sleep(Duration::from_secs(4));
    assert_eq!(model.times(), then, "it goes on");
    picture(&desk, "stopped");
}

#[test]
#[ignore = "takes over the desktop"]
fn guide_mode() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    // Guide mode: the ring shows the place, takes no clicks, and is not in the model's pictures.
    let (width, height) = desk.screen_size().unwrap();
    let spot = (width as i32 / 3, height as i32 / 3);
    // The model's pictures are no wider than 1280, as the settings have it.
    let there = |v: i32| (v as f64 * (1280.0 / width.max(height)).min(1.0)).round() as i32;
    model.will([json!([{"name": "left_click", "coordinate": [there(spot.0), there(spot.1)]}])]);
    orb.open(at);
    orb.press("Guide me");
    desk.type_text("show me where").unwrap();
    desk.key_combo(&["enter".into()]).unwrap();
    let ring = wait("the ring", || {
        window(RING, |_| true).map(|w| w.0).filter(|h| visible(*h))
    });
    let says = orb.wait_for("Working. your turn");
    println!("  the guide: {says}");
    picture(&desk, "guide");
    let r = rect(ring);
    let middle = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    println!("  the ring is at {middle:?} for {spot:?}");
    assert!((middle.0 - spot.0).abs() <= 2 && (middle.1 - spot.1).abs() <= 2);
    assert_ne!(crate::under(spot.0, spot.1), ring, "it takes clicks");
    orb.press("Done");
    orb.wait_for("Done");
    assert!(!visible(ring), "the ring stays");
    no_orb_in(&model.asked(), &desk, at, "guide");
    orb.open(at);
    orb.press("Guide me");
    desk.key_combo(&["esc".into()]).unwrap();
}

#[test]
#[ignore = "takes over the desktop"]
fn the_history_in_the_settings() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    model.will([]);
    orb.run(at, "nothing to do");
    orb.wait_for("Done");
    let _ = start().0.wait();
    wait("settings", || app.shown(SETTINGS));
    sleep(Duration::from_secs(2));
    let view = desk.ui_view().unwrap();
    let history = view.controls.iter().find(|c| c.label.contains("History"));
    desk.ui_press(history.expect("no History in the settings").id)
        .unwrap();
    sleep(Duration::from_secs(1));
    picture(&desk, "history");
    let settings = crate::Orb::new(app.shown(SETTINGS).unwrap());
    let listed = settings.text();
    println!("  history: {listed}");
    // Each row is named by how it ended; the tasks are in the picture.
    assert!(listed.contains("It is all done"), "{listed}");
}
