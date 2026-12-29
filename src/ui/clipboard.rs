//! Text to the system clipboard, with the result reported. Every copy button goes through
//! `UltraLogApp::copy_text_noting`, so a failed write is an error toast and never a
//! "copied" one (D13: the Histogram said "Result copied" whatever happened).
//!
//! Tests never touch the real clipboard: under `cfg(test)` the write goes to a thread-local
//! that a test can read back or make fail.

use rust_i18n::t;

use crate::app::UltraLogApp;

#[cfg(not(test))]
fn write(text: String) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
thread_local! {
    /// What the last copy wrote, and the error the next copies return (tests).
    static TEST_CLIPBOARD: std::cell::RefCell<(Option<String>, Option<String>)> =
        const { std::cell::RefCell::new((None, None)) };
}

#[cfg(test)]
fn write(text: String) -> Result<(), String> {
    TEST_CLIPBOARD.with_borrow_mut(|(last, fail)| match fail {
        Some(e) => Err(e.clone()),
        None => {
            *last = Some(text);
            Ok(())
        }
    })
}

/// Make every copy on this thread fail with `error` (`None`: succeed again).
#[cfg(test)]
pub(crate) fn fail_with(error: Option<&str>) {
    TEST_CLIPBOARD.with_borrow_mut(|(_, fail)| *fail = error.map(str::to_string));
}

/// The text the last successful copy on this thread wrote.
#[cfg(test)]
pub(crate) fn last_copied() -> Option<String> {
    TEST_CLIPBOARD.with_borrow(|(last, _)| last.clone())
}

impl UltraLogApp {
    /// Put text on the clipboard: `copied` as a success toast, or the failure as an error
    /// toast. Returns whether the text is on the clipboard.
    #[track_caller]
    pub(crate) fn copy_text_noting(&mut self, text: String, copied: &str) -> bool {
        match write(text) {
            Ok(()) => {
                self.show_toast_success(copied);
                true
            }
            Err(e) => {
                self.show_toast_error(&format!("{}: {e}", t!("table_gen.copy_failed")));
                false
            }
        }
    }
}
