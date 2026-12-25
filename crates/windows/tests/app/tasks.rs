//! Tasks typed in the orb, with a model that is this test: a question answered no and yes, a note
//! written, the emergency stop, guide mode, the history.

use std::thread::sleep;
use std::time::{Duration, Instant};

use image::RgbaImage;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use serde_json::json;

use crate::model::{Asked, Model};
use crate::{SETTINGS, picture, rect, start, visible, wait, window};

const RING: &str = "myDive guide";

/// The average colour of the orb's middle in a picture of the desktop, whatever its size.
fn colour_at(img: &RgbaImage, desk: &WindowsPlatform, at: (i32, i32)) -> [i32; 3] {
    let scale = img.width() as f64 / desk.screen_size().unwrap().0;
    let (mut sum, mut n) = ([0i64; 3], 0);
    for dx in -20..20 {
        for dy in -20..20 {
            let to = |v: i32| (v as f64 * scale) as u32;
            let p = img.get_pixel(to(at.0 + dx), to(at.1 + dy)).0;
            (0..3).for_each(|c| sum[c] += p[c] as i64);
            n += 1;
        }
    }
    sum.map(|s| (s / n) as i32)
}

/// Every picture the model got has something else where the user's screen had the orb: what is
/// behind it, not the grey a window that is kept out is painted with.
fn no_orb_in(asked: &[Asked], desk: &WindowsPlatform, orb: (i32, i32), name: &str) {
    let mut pictures = 0;
    for a in asked {
        let Some(img) = &a.picture else { continue };
        let folder = std::path::PathBuf::from(std::env::var("MYDIVE_DESKTOP_TEST").unwrap());
        img.save(folder.join(format!("model-{name}-{pictures}.png")))
            .unwrap();
        let (model, user) = (colour_at(img, desk, orb), colour_at(&a.screen, desk, orb));
        println!("  picture {pictures} of {name}: {model:?}, on the screen {user:?}");
        let apart: i32 = (0..3).map(|c| (model[c] - user[c]).abs()).sum();
        assert!(apart > 60, "the orb is in picture {pictures}");
        assert!(
            model.iter().any(|c| (c - 128).abs() > 4),
            "a grey window is in picture {pictures}"
        );
        pictures += 1;
    }
    assert!(pictures > 0, "no picture");
}

fn front(desk: &WindowsPlatform) -> String {
    desk.front_app().unwrap_or_default().to_lowercase()
}

#[test]
#[ignore = "takes over the desktop"]
fn typed_in_the_orb() {
    let desk = WindowsPlatform::new();
    let model = Model::start();
    let app = start();
    let orb = app.ready();
    let at = orb.center();

    // Closing an app is asked about: a no leaves it there, and the model is told.
    model.will([
        json!([{"name": "open_app", "app": "Notepad"}]),
        json!([{"name": "key", "text": "alt+f4"}]),
    ]);
    orb.run(at, "close the notes");
    let asks = orb.wait_for("Needs you");
    assert!(asks.contains("alt+f4") || asks.contains("f4"), "{asks}");
    picture(&desk, "question");
    orb.press("Deny");
    let end = orb.wait_for("Done");
    assert!(end.contains("It is all done"), "{end}");
    assert!(front(&desk).contains("notepad"), "{}", front(&desk));
    let asked = model.asked();
    println!("  after the no the model reads: {}", &asked[2].text);
    no_orb_in(&asked, &desk, at, "question");

    // A yes closes it.
    model.will([
        json!([{"name": "open_app", "app": "Notepad"}]),
        json!([{"name": "key", "text": "alt+f4"}]),
    ]);
    orb.run(at, "close the notes, really");
    orb.wait_for("Needs you");
    orb.press("Allow");
    orb.wait_for("Done");
    wait("Notepad closed", || {
        (!front(&desk).contains("notepad")).then_some(())
    });

    // A task that writes: the keys go to the app and not to the orb they were typed in.
    model.will([
        json!([{"name": "open_app", "app": "Notepad"}]),
        json!([{"name": "key", "text": "ctrl+n"}, {"name": "type", "text": "a note from the orb"}]),
    ]);
    orb.run(at, "write a note");
    orb.wait_for("Done");
    picture(&desk, "task-done");
    let written = desk.focused_text().map(|(text, _)| text);
    assert_eq!(written.as_deref(), Some("a note from the orb"));
    no_orb_in(&model.asked(), &desk, at, "task");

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

    // Guide mode: the ring shows the place, takes no clicks, and is not in the model's pictures.
    let (width, height) = desk.screen_size().unwrap();
    let spot = (width as i32 / 3, height as i32 / 3);
    let picture_width = model.asked().pop().and_then(|a| a.picture).unwrap().width();
    let there = |v: i32| (v as f64 * picture_width as f64 / width).round() as i32;
    model.will([json!([{"name": "left_click", "coordinate": [there(spot.0), there(spot.1)]}])]);
    orb.open(at);
    orb.press("Guide me");
    desk.type_text("show me where").unwrap();
    desk.key_combo(&["return".into()]).unwrap();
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

    // The settings have the five tasks.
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
    for task in [
        "close the notes, really",
        "write a note",
        "never end",
        "show me where",
    ] {
        assert!(listed.contains(task), "{task} is not in the history");
    }
}
