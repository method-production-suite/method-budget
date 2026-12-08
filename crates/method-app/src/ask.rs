//! Every question the app asks from Rust, and the one rule they share: only
//! pressing a button that names an action does it. Escape, closing the
//! question, or an answer not known here is Cancel.
//!
//! Two ways to ask:
//!
//! - **In the window** ([`replace`]), before a save replaces a file: Cancel has
//!   the focus, so Enter is safe too. The page shows it (ui/js/ask.js).
//! - **In a system dialog** ([`either`]), about unsaved changes on the way out,
//!   and for `replace` if the page doesn't answer.
//!
//! The dialog plugin doesn't say that someone backed out: it answers with the
//! **last** button, whatever that one says. So Cancel is always the last
//! button ([`Question::buttons`]), and no caller puts the buttons in order.
//! A test below fails if a system dialog is shown from anywhere else. (The
//! page's own questions all go through ui/js/modal.js; the same test.)

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

/// Sent to a window: a [`PageQuestion`] for it to ask.
const QUESTION: &str = "question";
/// Sent to a window: the id of a question nobody waits for any more.
const QUESTION_OVER: &str = "question-over";
/// How long a page has to say it is there.
const HERE_WITHIN: Duration = Duration::from_secs(5);
/// How often to see that the window being asked can still be seen.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// A question for a page (ui/js/ask.js).
#[derive(Clone, Serialize)]
struct PageQuestion {
    id: u64,
    title: String,
    message: String,
    action: String,
}

/// Questions waiting for a page's answer.
#[derive(Default)]
pub struct Waiting(Mutex<Asked>);

#[derive(Default)]
struct Asked {
    last: u64,
    /// By id: the window asked, and where its answer goes (`None`: the page
    /// is there).
    open: HashMap<u64, (String, Sender<Option<bool>>)>,
    /// The windows the app has hidden. (Asking the system instead would count
    /// a minimized window, and all of them once the app is hidden.)
    hidden: HashSet<String>,
}

impl Waiting {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new question for the window `label`.
    fn add(&self, label: &str) -> (u64, Receiver<Option<bool>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut a = self.lock();
        a.last += 1;
        let id = a.last;
        a.open.insert(id, (label.to_string(), tx));
        (id, rx)
    }

    /// The app hides the window `label`, or shows it.
    pub fn set_hidden(&self, label: &str, hidden: bool) {
        let mut a = self.lock();
        if hidden {
            a.hidden.insert(label.to_string());
        } else {
            a.hidden.remove(label);
        }
    }

    fn is_hidden(&self, label: &str) -> bool {
        self.lock().hidden.contains(label)
    }

    /// What window `label` says to question `id`. False when it isn't one
    /// waiting for that window; an answer ends it.
    fn answer(&self, label: &str, id: u64, yes: Option<bool>) -> bool {
        let mut a = self.lock();
        let heard = match a.open.get(&id) {
            Some((asked, tx)) if asked == label => tx.send(yes).is_ok(),
            _ => return false,
        };
        if yes.is_some() {
            a.open.remove(&id);
        }
        heard
    }

    /// Waits for question `id`'s answer. `None` when the page never said it
    /// was there; false once `in_sight` says its window is closed or hidden.
    fn wait(
        &self,
        id: u64,
        rx: &Receiver<Option<bool>>,
        (here_within, look_every): (Duration, Duration),
        in_sight: impl Fn() -> bool,
    ) -> Option<bool> {
        let mut here = false;
        let answer = loop {
            match rx.recv_timeout(if here { look_every } else { here_within }) {
                Ok(Some(yes)) => break Some(yes),
                Ok(None) => here = true,
                Err(RecvTimeoutError::Timeout) if in_sight() => {
                    if !here {
                        break None;
                    }
                }
                Err(_) => break Some(false),
            }
        };
        self.lock().open.remove(&id);
        answer
    }
}

/// The page's answer to question `id`: that it is there (`yes` left out), or
/// yes or no. False when that question isn't waiting for this window.
#[tauri::command]
pub fn answer_question<R: Runtime>(
    window: WebviewWindow<R>,
    waiting: State<'_, Waiting>,
    id: u64,
    yes: Option<bool>,
) -> bool {
    waiting.answer(window.label(), id, yes)
}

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

/// Asks, in `window`, before a save replaces a file. True only when Replace
/// was pressed; Cancel has the focus. Blocks, as the Save dialog does, so
/// never on the event loop.
pub fn replace<R: Runtime>(window: &WebviewWindow<R>, title: String, message: String) -> bool {
    let action = crate::i18n::tr("dialog.replace");
    let app = window.app_handle();
    let waiting = app.state::<Waiting>();
    let (id, rx) = waiting.add(window.label());
    let question = PageQuestion {
        id,
        title: title.clone(),
        message: message.clone(),
        action: action.clone(),
    };
    // Where it can be seen: a window that was minimized, or behind.
    let _ = window.unminimize();
    let _ = window.set_focus();
    let _ = app.emit_to(window.label(), QUESTION, question);
    let in_sight =
        || app.get_webview_window(window.label()).is_some() && !waiting.is_hidden(window.label());
    let answer = waiting.wait(id, &rx, (HERE_WITHIN, LOOK_EVERY), in_sight);
    if !in_sight() {
        // Not still there, doing nothing, when the window is shown again.
        let _ = app.emit_to(window.label(), QUESTION_OVER, id);
    }
    answer.unwrap_or_else(|| system(window, title, message, action))
}

/// The same question in a system dialog. Escape is Cancel, but Enter may not
/// be: the plugin can't make Cancel both the first button and the last.
fn system<R: Runtime>(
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

    const SOON: (Duration, Duration) = (Duration::from_millis(50), Duration::from_millis(10));

    #[test]
    fn only_the_window_asked_answers_and_only_once() {
        let w = Waiting::default();
        let (id, rx) = w.add("main");
        assert!(!w.answer("tools", id, Some(true)));
        assert!(!w.answer("main", id + 1, Some(true)));
        assert!(w.answer("main", id, None), "it is there");
        assert!(w.answer("main", id, Some(false)));
        assert!(!w.answer("main", id, Some(true)), "answered already");
        assert_eq!(w.wait(id, &rx, SOON, || true), Some(false));
        let (id, rx) = w.add("main");
        assert!(w.answer("main", id, Some(true)));
        assert_eq!(w.wait(id, &rx, SOON, || true), Some(true));
    }

    #[test]
    fn a_window_that_goes_away_is_cancel() {
        let w = Waiting::default();
        let (id, rx) = w.add("main");
        assert!(w.answer("main", id, None));
        let looks = std::cell::Cell::new(0);
        let answer = w.wait(id, &rx, SOON, || {
            looks.set(looks.get() + 1);
            looks.get() < 3
        });
        assert_eq!((answer, looks.get()), (Some(false), 3));
        assert!(!w.answer("main", id, Some(true)), "too late");
    }

    #[test]
    fn a_window_that_is_hidden_is_cancel() {
        let w = Waiting::default();
        w.set_hidden("tools", true);
        let (id, rx) = w.add("tools");
        assert!(w.answer("tools", id, None));
        let answer = w.wait(id, &rx, SOON, || !w.is_hidden("tools"));
        assert_eq!(answer, Some(false));
        // Nor is a system dialog put up on one whose page says nothing.
        let (id, rx) = w.add("tools");
        let answer = w.wait(id, &rx, SOON, || !w.is_hidden("tools"));
        assert_eq!(answer, Some(false));
        // Shown again, it is asked as ever. The other windows always were.
        w.set_hidden("tools", false);
        assert!(!w.is_hidden("tools") && !w.is_hidden("main"));
    }

    /// Wherever a window is shown or hidden, [`Waiting`] hears of it.
    #[test]
    fn every_hidden_window_is_known() {
        let hides = holding("src", "rs", &["w.hide()", ".hide();"]);
        let says = holding("src", "rs", &["().set_hidden("]);
        assert_eq!(
            hides.iter().filter(|f| *f != "ask.rs").collect::<Vec<_>>(),
            ["setupwin.rs", "tools.rs"]
        );
        assert_eq!(
            says.iter().filter(|f| *f != "ask.rs").collect::<Vec<_>>(),
            ["setupwin.rs", "tools.rs"]
        );
    }

    #[test]
    fn a_page_that_is_not_there_is_asked_about_elsewhere() {
        let w = Waiting::default();
        let (id, rx) = w.add("main");
        assert_eq!(w.wait(id, &rx, SOON, || true), None);
        assert!(!w.answer("main", id, None), "the page shows nothing now");
    }

    /// Every window that saves can answer, and starts listening.
    #[test]
    fn every_window_answers() {
        let allow = "\"allow-answer-question\"";
        for caps in [
            include_str!("../capabilities/main.json"),
            include_str!("../capabilities/tools.json"),
            include_str!("../capabilities/setup.json"),
        ] {
            assert!(caps.contains(allow));
        }
        assert!(include_str!("../ui/js/boot.js").contains("listenForQuestions("));
        assert!(include_str!("../ui/js/ask.js").contains(&format!("'{QUESTION}'")));
        assert!(include_str!("../ui/js/ask.js").contains(&format!("'{QUESTION_OVER}'")));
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

    /// Every Open and Save window is shown by filewin.rs, which sees to the
    /// Edit menu.
    #[test]
    fn every_file_window_goes_through_filewin() {
        let words = [
            "blocking_pick_",
            "blocking_save_",
            ".pick_file",
            ".pick_folder",
            ".save_file(",
        ];
        assert_eq!(
            holding("src", "rs", &words),
            ["ask.rs", "filewin.rs"],
            "(ask.rs: this test)"
        );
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
