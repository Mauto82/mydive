//! What the settings, the keys and the profiles tell the user.

mydive_core::notices! {
    NO_MODEL = "no_model", "choose a model in Settings";
    KEY_MISSING = "key_missing", "add your {provider} API key in Settings";
    KEYCHAIN_READ = "keychain_read", "cannot read the keychain";
    KEYCHAIN_WRITE = "keychain_write", "cannot write the keychain";
    PROFILE_TOO_LONG = "profile_too_long",
        "the instructions are {n} characters long, at most {max}: every step of every task sends them to the model";
    PROFILE_EMPTY = "profile_empty", "the file holds no instructions";
}
