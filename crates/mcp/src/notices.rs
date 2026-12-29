//! What the server asks the user on this machine, in the dialog or the app's bubble.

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
