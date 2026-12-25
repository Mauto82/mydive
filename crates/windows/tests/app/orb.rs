//! The orb as the user has it: what it says and its buttons, read through UI Automation, and used
//! with the mouse.

use std::thread::sleep;
use std::time::Duration;

use mydive_core::action::Button;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
    UIA_ButtonControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::{rect, under, wait};

pub struct Orb {
    pub window: HWND,
    auto: IUIAutomation,
    desk: WindowsPlatform,
}

impl Orb {
    pub fn new(window: HWND) -> Self {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let auto = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
        Self {
            window,
            auto: auto.unwrap(),
            desk: WindowsPlatform::new(),
        }
    }

    fn elements(&self) -> Vec<(String, bool, IUIAutomationElement)> {
        let read = || unsafe {
            let all = self.auto.CreateTrueCondition()?;
            let root = self.auto.ElementFromHandle(self.window)?;
            let list = root.FindAll(TreeScope_Descendants, &all)?;
            let mut out = Vec::new();
            for i in 0..list.Length()? {
                let el = list.GetElement(i)?;
                let button = el.CurrentControlType()? == UIA_ButtonControlTypeId;
                out.push((el.CurrentName()?.to_string(), button, el));
            }
            windows::core::Result::Ok(out)
        };
        // The page changes while it is read.
        read().unwrap_or_default()
    }

    /// "Working. myDive wants…": how the orb is, and what it says about it.
    pub fn says(&self) -> String {
        let all = self.elements().into_iter();
        let label = |(name, button, _): (String, bool, _)| {
            let said = name.strip_prefix("myDive: ")?.to_string();
            button.then_some(said)
        };
        all.filter_map(label).next().unwrap_or_default()
    }

    /// Everything written in it.
    pub fn text(&self) -> String {
        let all = self.elements().into_iter().map(|(name, _, _)| name);
        all.collect::<Vec<_>>().join(" | ")
    }

    pub fn wait_for(&self, state: &str) -> String {
        let mut last = String::new();
        wait(&format!("orb: {state}"), || {
            let now = self.says();
            if now != last {
                println!("    the orb: {now}");
                last = now.clone();
            }
            now.starts_with(state).then_some(now)
        })
    }

    /// Where a button is, in pixels of the desktop.
    fn button(&self, name: &str) -> Option<(i32, i32)> {
        let mut all = self.elements().into_iter();
        let (_, _, el) = all.find(|(n, button, _)| {
            // A choice has its mark in its name.
            *button && n.trim_start_matches(['○', '●', ' ']) == name
        })?;
        let r = unsafe { el.CurrentBoundingRectangle() }.ok()?;
        (r.right > r.left).then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    }

    fn click(&self, (x, y): (i32, i32)) {
        self.desk.mouse_move(x as f64, y as f64).unwrap();
        wait("the click's window", || {
            (under(x, y) == self.window).then_some(())
        });
        self.desk.click(Button::Left, 1, &[]).unwrap();
    }

    pub fn press(&self, name: &str) {
        wait(name, || self.button(name));
        // The first half second of a question takes no answer, and its bubble grows meanwhile.
        sleep(Duration::from_millis(700));
        let at = wait(name, || self.button(name));
        self.click(at);
        println!("  pressed {name} at {at:?}");
    }

    /// An answer: the question goes away. One that stays is a click that got lost: it is said, with
    /// a picture, before the second one.
    pub fn answer(&self, name: &str) {
        self.press(name);
        sleep(Duration::from_secs(3));
        if let Some(at) = self.button(name) {
            println!(
                "  LOST CLICK: {name} is still there, at {at:?}: {}",
                self.says()
            );
            crate::picture(&self.desk, "lost-click");
            self.press(name);
        }
    }

    /// The middle of the orb: at the right end of its window, or at the left one.
    pub fn center(&self) -> (i32, i32) {
        let r = rect(self.window);
        let at = |x: i32, y: i32| crate::orb_drawn(&self.desk, x, y).then_some((x, y));
        wait("the orb's place", || {
            [
                (r.right - 44, r.bottom - 44),
                (r.left + 44, r.bottom - 44),
                (r.right - 44, r.top + 44),
                (r.left + 44, r.top + 44),
            ]
            .into_iter()
            .find_map(|(x, y)| at(x, y))
        })
    }

    /// Opens the field with a click, once more when a final word is there: the first closes it.
    pub fn open(&self, center: (i32, i32)) {
        self.click(center);
        wait("keys in the orb", || {
            (unsafe { GetForegroundWindow() } == self.window).then_some(())
        });
        sleep(Duration::from_secs(1));
    }

    pub fn run(&self, center: (i32, i32), task: &str) {
        self.open(center);
        self.desk.type_text(task).unwrap();
        sleep(Duration::from_millis(300));
        self.desk.key_combo(&["enter".into()]).unwrap();
    }
}
