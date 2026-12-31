//! What the server asks the user on this machine, in the dialog or the app's bubble, and the same
//! for somebody elsewhere.

use mydive_core::Notice;
use mydive_core::notice;

mydive_core::notices! {
    RESUME_MOVED = "resume_moved",
        "myDive stopped because you moved the mouse.\n\nLet it continue using the mouse and keyboard?";
    RESUME_KILLED = "resume_killed",
        "myDive stopped because you pressed ⌘⇧⎋.\n\nLet it continue using the mouse and keyboard?";
    /// The user said no to `what`, one action.
    RESUME_DENIED = "resume_denied",
        "myDive stopped because you said no to: {what}.\n\nLet it continue using the mouse and keyboard?";
    RESUME_DENIED_SCRIPTS = "resume_denied_scripts",
        "myDive stopped because you did not allow scripts in {app}.\n\nLet it continue using the mouse and keyboard?";
}

/// The question for somebody who is not at that computer: "you moved the mouse" would be wrong.
/// Other notices, and what the core wrote for them ([`mydive_core::far`]), stay as they are.
pub fn from_afar(q: &Notice) -> String {
    let mut end = ".";
    let because = if q.is(&notice::RESUME) || q.is(&RESUME_MOVED) {
        "somebody, or something, moved the mouse on the computer it controls".to_string()
    } else if q.is(&RESUME_KILLED) {
        "somebody pressed its stop keys on the computer it controls".to_string()
    } else if q.is(&RESUME_DENIED) || q.is(&RESUME_DENIED_SCRIPTS) {
        let what = q.args.get("what").map(String::as_str);
        end = "";
        format!(
            "you did not allow this, or did not answer in time:\n{}",
            what.unwrap_or("run a script")
        )
    } else {
        return q.text.clone();
    };
    format!(
        "myDive stopped because {because}{end}\n\nLet it go on using the mouse and keyboard there? \
         It takes a new look first, and asks again before a risky action. No answer is a no."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_question_speaks_to_somebody_at_the_computer_when_they_are_not() {
        for kind in ALL.iter().chain([&notice::RESUME]) {
            let q = kind.with(&[("what", &"press the button “Send”"), ("app", &"Blender")]);
            let text = from_afar(&q);
            assert_ne!(text, q.text, "{}", kind.code);
            for word in ["you moved", "you pressed", "⌘"] {
                assert!(!text.contains(word), "{}: {text}", kind.code);
            }
        }
        let raw = Notice::raw("On the computer it controls…");
        assert_eq!(from_afar(&raw), raw.text);
    }
}
