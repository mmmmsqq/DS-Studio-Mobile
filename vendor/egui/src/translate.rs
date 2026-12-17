//! Runtime text translation hook (DS Studio Mobile).
//!
//! `translate::set_hook` installs a function that maps an English UI string to
//! its translation. Returning `None` keeps the original text.

use std::cell::Cell;
use std::sync::RwLock;

type Hook = fn(&str) -> Option<String>;

static HOOK: RwLock<Option<Hook>> = RwLock::new(None);

thread_local! {
    /// While above zero, [`tr`] returns its input as written: plugin names, their editors and parameters, and
    /// file, preset and sample names. See [`untranslated`].
    static SUSPENDED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` with translation suspended: every string drawn inside is shown as written. For text that is content
/// rather than the app's own interface — a plugin's name, its panel labels and parameters, a preset or sample name.
/// Nesting is fine: the language comes back when the outermost call ends.
pub fn untranslated<R>(f: impl FnOnce() -> R) -> R {
    SUSPENDED.with(|s| s.set(s.get() + 1));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            SUSPENDED.with(|s| s.set(s.get().saturating_sub(1)));
        }
    }
    let _guard = Guard;
    f()
}

/// Installs the process-wide translation hook.
pub fn set_hook(f: Hook) {
    *HOOK.write().unwrap() = Some(f);
}

/// Translates `s`, or returns it unchanged when no hook/entry exists.
pub fn tr(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    if SUSPENDED.with(|s| s.get() > 0) {
        return s.to_owned();
    }
    if let Ok(guard) = HOOK.read() {
        if let Some(f) = *guard {
            if let Some(out) = f(s) {
                return out;
            }
        }
    }
    s.to_owned()
}
