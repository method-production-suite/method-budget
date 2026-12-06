//! Every question the app asks in a system dialog, and the one rule they
//! share: only pressing a button that names an action does it. Escape,
//! closing the question, or an answer not known here is Cancel.
//!
//! The dialog plugin doesn't say that someone backed out: it answers with the
//! **last** button, whatever that one says. So Cancel is always the last
//! button ([`Question::buttons`]), and no caller puts the buttons in order.
//! A test below fails if a system dialog is shown from anywhere else. (The
//! page's own questions all go through ui/js/modal.js; the same test.)

use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

/// A question: the actions on offer (one or two), and Cancel.
struct Question {
    actions: Vec<String>,
    cancel: String,
}

impl Question {
    fn new<const N: usize>(actions: [String; N]) -> Question {
        const { assert!(N == 1 || N == 2, "one action or two") };
        Question {
            actions: actions.into(),
            cancel: crate::i18n::tr("dialog.cancel"),
        }
    }

    /// The buttons, Cancel last.
    fn buttons(&self) -> MessageDialogButtons {
        let cancel = self.cancel.clone();
        match self.actions.as_slice() {
            [a, b] => MessageDialogButtons::YesNoCancelCustom(a.clone(), b.clone(), cancel),
            rest => MessageDialogButtons::OkCancelCustom(rest[0].clone(), cancel),
        }
    }

    /// Which action was chosen, if one was.
    fn chosen(&self, answer: &MessageDialogResult) -> Option<usize> {
        match answer {
            // First, in case a translation gives an action the same word.
            MessageDialogResult::Custom(label) if *label == self.cancel => None,
            MessageDialogResult::Custom(label) => self.actions.iter().position(|a| a == label),
            _ => None,
        }
    }
}

/// Asks `message`: `action`, or Cancel. True only when `action` was pressed.
/// Blocks, as the Save dialog does, so never on the event loop.
pub fn one<R: Runtime>(
    window: &WebviewWindow<R>,
    title: String,
    message: String,
    action: String,
) -> bool {
    let q = Question::new([action]);
    let answer = warning(window.dialog().message(message), title)
        .buttons(q.buttons())
        .parent(window)
        .blocking_show_with_result();
    q.chosen(&answer).is_some()
}

/// Asks `message`: either of `actions`, or Cancel. Calls `then` with which
/// (0 or 1) when one was pressed, and not at all otherwise. Never blocks.
pub fn either<R: Runtime>(
    app: &AppHandle<R>,
    title: String,
    message: String,
    actions: [String; 2],
    then: impl FnOnce(usize) + Send + 'static,
) {
    let q = Question::new(actions);
    let mut dialog = warning(app.dialog().message(message), title).buttons(q.buttons());
    if let Some(w) = app.get_webview_window(crate::tools::MAIN) {
        dialog = dialog.parent(&w);
    }
    dialog.show_with_result(move |answer| {
        if let Some(i) = q.chosen(&answer) {
            then(i);
        }
    });
}

/// Says something went wrong. There is nothing to choose, only OK. Blocks.
pub fn tell<R: Runtime>(window: &WebviewWindow<R>, title: String, message: String) {
    window
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Error)
        .parent(window)
        .blocking_show();
}

fn warning<R: Runtime>(d: MessageDialogBuilder<R>, title: String) -> MessageDialogBuilder<R> {
    d.title(title).kind(MessageDialogKind::Warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn question(actions: &[&str]) -> Question {
        Question {
            actions: actions.iter().map(|a| a.to_string()).collect(),
            cancel: "Cancel".into(),
        }
    }

    /// What the plugin answers when someone backs out: the last button.
    fn backed_out(b: MessageDialogButtons) -> MessageDialogResult {
        match b {
            MessageDialogButtons::OkCancelCustom(_, last)
            | MessageDialogButtons::YesNoCancelCustom(_, _, last) => {
                MessageDialogResult::Custom(last)
            }
            other => panic!("buttons this test doesn't know: {other:?}"),
        }
    }

    #[test]
    fn only_the_named_action_does_it() {
        for actions in [&["Replace"][..], &["Save", "Discard"]] {
            let q = question(actions);
            for (i, a) in actions.iter().enumerate() {
                let pressed = MessageDialogResult::Custom(a.to_string());
                assert_eq!(q.chosen(&pressed), Some(i));
            }
            assert_eq!(q.chosen(&backed_out(q.buttons())), None);
            for other in [
                MessageDialogResult::Yes,
                MessageDialogResult::No,
                MessageDialogResult::Ok,
                MessageDialogResult::Cancel,
                MessageDialogResult::Custom(String::new()),
                MessageDialogResult::Custom("Something else".into()),
            ] {
                assert_eq!(q.chosen(&other), None, "{other:?}");
            }
        }
    }

    #[test]
    fn a_label_that_reads_the_same_as_cancel_is_cancel() {
        let q = question(&["Cancel"]);
        assert_eq!(
            q.chosen(&MessageDialogResult::Custom("Cancel".into())),
            None
        );
    }

    fn sources(dir: &Path, ext: &str, into: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                sources(&p, ext, into);
            } else if p.extension().is_some_and(|e| e == ext) {
                into.push(p);
            }
        }
    }

    /// The files under `dir` that hold any of `words`.
    fn holding(dir: &str, ext: &str, words: &[&str]) -> Vec<String> {
        let mut files = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(dir),
            ext,
            &mut files,
        );
        assert!(files.len() > 30, "{dir} wasn't read ({})", files.len());
        let mut found: Vec<String> = files
            .iter()
            .filter(|p| {
                let text = std::fs::read_to_string(p).unwrap();
                words.iter().any(|w| text.contains(w))
            })
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        found
    }

    /// No question goes around this file: a system dialog is shown only here.
    #[test]
    fn every_system_question_is_asked_here() {
        let words = [
            "MessageDialog",
            ".message(",
            "show_with_result",
            "blocking_show(",
            "rfd::",
        ];
        assert_eq!(holding("src", "rs", &words), ["ask.rs"]);
    }

    /// The page's questions are all modal.js's, where Escape, a click outside
    /// and Cancel do nothing but close it (scripts/web-smoke.mjs tries it).
    #[test]
    fn every_question_in_the_page_goes_through_modal_js() {
        let words = [
            "modal-backdrop",
            "popover-backdrop",
            "modal-root",
            "showModal(",
            "window.confirm",
            "window.alert",
            "window.prompt",
            "plugin:dialog",
            "__TAURI__.dialog",
        ];
        assert_eq!(holding("ui/js", "js", &words), ["modal.js"]);
        // Nor may the page show a system dialog itself.
        assert_eq!(
            holding_json("capabilities", "dialog:"),
            Vec::<String>::new()
        );
    }

    fn holding_json(dir: &str, word: &str) -> Vec<String> {
        let mut files = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(dir),
            "json",
            &mut files,
        );
        assert!(!files.is_empty(), "{dir} wasn't read");
        files
            .iter()
            .filter(|p| std::fs::read_to_string(p).unwrap().contains(word))
            .map(|p| p.display().to_string())
            .collect()
    }
}
