//! The app opens: its windows, where they are and where they take clicks. The first thing it does on
//! the machine: the settings open by themselves only once.

use std::thread::sleep;
use std::time::Duration;

use mydive_core::action::Button;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, PostMessageW, SPI_GETWORKAREA,
    SystemParametersInfoW, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::{ORB, SETTINGS, orb_drawn, picture, rect, start, under, wait};

#[test]
#[ignore = "takes over the desktop"]
fn its_windows_and_the_orb() {
    let desk = WindowsPlatform::new();
    let app = start();

    // The first time the settings open by themselves; the orb is there, and no taskbar button.
    let settings = wait("settings", || app.shown(SETTINGS));
    let orb = wait("orb", || app.shown(ORB));
    sleep(Duration::from_secs(4));
    picture(&desk, "first-time");
    let style = unsafe { GetWindowLongW(orb, GWL_EXSTYLE) } as u32;
    assert!(style & WS_EX_TOPMOST.0 != 0, "{style:x}");
    assert!(style & WS_EX_TOOLWINDOW.0 != 0, "{style:x}");
    assert!(style & WS_EX_APPWINDOW.0 == 0, "{style:x}");

    // Closing the settings leaves myDive running.
    unsafe { PostMessageW(Some(settings), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    wait("settings closed", || {
        app.shown(SETTINGS).is_none().then_some(())
    });
    assert!(app.shown(ORB).is_some());

    // The orb is in the work area, in the corner its window opens from.
    let mut work = RECT::default();
    let to = Some((&raw mut work).cast());
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, to, Default::default()) }.unwrap();
    let r = rect(orb);
    println!("  work area {work:?}, orb's window {r:?}");
    assert!(r.right <= work.right && r.bottom <= work.bottom);
    let at = (r.right - 44, r.bottom - 44);
    let empty = (r.left + 40, r.top + 40);

    // Clicks go through the empty part of its window, and reach the orb.
    desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    wait("clicks through", || {
        (under(empty.0, empty.1) != orb).then_some(())
    });
    desk.mouse_move(at.0 as f64, at.1 as f64).unwrap();
    wait("clicks on the orb", || {
        (under(at.0, at.1) == orb).then_some(())
    });
    picture(&desk, "orb");

    // A click opens the field, with the keys.
    desk.click(Button::Left, 1, &[]).unwrap();
    wait("keys in the orb", || {
        (unsafe { GetForegroundWindow() } == orb).then_some(())
    });
    sleep(Duration::from_secs(1));
    desk.type_text("open the calculator @ 5%").unwrap();
    picture(&desk, "field");
    let view = desk.ui_view().unwrap();
    println!(
        "{}",
        view.controls
            .iter()
            .map(|c| format!("    {c:?}\n"))
            .collect::<String>()
    );
    let typed =
        |c: &mydive_core::ui::Control| format!("{c:?}").contains("open the calculator @ 5%");
    assert!(view.controls.iter().any(typed), "the text is not there");
    desk.key_combo(&["esc".into()]).unwrap();

    // The kill switch is taken, by the app.
    let keys = MOD_CONTROL | MOD_ALT;
    let free = unsafe { RegisterHotKey(None, 1, keys, VK_ESCAPE.0 as u32) };
    if free.is_ok() {
        let _ = unsafe { UnregisterHotKey(None, 1) };
        panic!("Ctrl+Alt+Esc is nobody's");
    }

    // Dragged by the disc on its rim, it goes where it is let go.
    let grip = view
        .controls
        .iter()
        .find(|c| c.label.contains("Move myDive"))
        .expect("no grip");
    let from = grip.center.expect("the grip has no place");
    desk.drag(from, (from.0 - 500.0, from.1 - 300.0), &[])
        .unwrap();
    sleep(Duration::from_secs(1));
    picture(&desk, "dragged");
    let left_at = rect(orb);
    println!("  from {r:?} to {left_at:?}");
    assert_ne!(r, left_at);

    // Started again, the first copy shows its settings and the second ends.
    let mut second = start();
    let ended = wait("the second copy's end", || second.0.try_wait().unwrap());
    assert!(ended.success());
    wait("settings again", || app.shown(SETTINGS));
    picture(&desk, "second-start");
    let at = (left_at.left + 44, left_at.bottom - 44);
    assert!(
        orb_drawn(&desk, at.0, at.1),
        "not drawn where it was let go"
    );
    drop(app);
    sleep(Duration::from_secs(1));

    // After a restart the orb is drawn where it was left, at the left end of its window (it opens
    // toward the middle of the display), and the settings stay closed.
    assert!(
        !orb_drawn(&desk, at.0, at.1),
        "the orb's colours without the orb"
    );
    desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    for n in 1..=3 {
        let app = start();
        let orb = wait("orb after a restart", || app.shown(ORB));
        wait("the same place", || (rect(orb) == left_at).then_some(()));
        sleep(Duration::from_secs(3));
        assert!(app.shown(SETTINGS).is_none());
        picture(&desk, &format!("restarted-{n}"));
        assert!(orb_drawn(&desk, at.0, at.1), "drawn elsewhere, restart {n}");
        desk.mouse_move(at.0 as f64, at.1 as f64).unwrap();
        wait("clicks on the orb, there", || {
            (under(at.0, at.1) == orb).then_some(())
        });
        desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    }
}
