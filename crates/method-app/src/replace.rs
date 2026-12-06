//! Asking before a save replaces a file the Save dialog didn't ask about.
//!
//! The system's Save dialog asks before replacing the name that was typed.
//! The app may then write another: it adds an extension the dialog left off
//! (`Pilot` becomes `Pilot.json`), and a CSV export is a file per table beside
//! the name (`Pilot - Topsheet.csv`...). Anyone's file could be there. So every
//! save that goes through the dialog asks here first ([`may_replace`]); a test
//! below sees to it.

use std::path::Path;

use tauri::{Runtime, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

/// Most files named in the question.
const LISTED: usize = 5;

/// The names of the files in `out` that are there already and that the Save
/// dialog, which asked about `picked`, didn't ask about.
pub fn unasked<'a>(picked: &Path, out: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    out.into_iter()
        .filter(|p| *p != picked && p.symlink_metadata().is_ok())
        .map(method_session::export::display_name)
        .collect()
}

/// The question about replacing `names`.
fn question(names: &[String]) -> String {
    if let [name] = names {
        return crate::i18n::tr_with("dialog.replace_one", &[("name", name)]);
    }
    let mut list = names[..names.len().min(LISTED)].join("\n");
    if names.len() > LISTED {
        list.push_str("\n…");
    }
    crate::i18n::tr_count("dialog.replace_many", names.len(), &[("list", &list)])
}

/// Whether to go ahead and write `out`, the Save dialog having given
/// `picked`: asks about any file the dialog didn't. Blocks, as the dialog
/// itself does.
pub fn may_replace<'a, R: Runtime>(
    window: &WebviewWindow<R>,
    picked: &Path,
    out: impl IntoIterator<Item = &'a Path>,
) -> bool {
    let names = unasked(picked, out);
    if names.is_empty() {
        return true;
    }
    ask(
        window,
        crate::i18n::tr("dialog.replace_title"),
        question(&names),
    )
}

/// Asks `message`, Replace or Cancel: true only when Replace was pressed.
///
/// Cancel must be the second button. Escape, or closing the question, is
/// reported as the second one, whatever it says: with Replace there, backing
/// out would replace the file.
pub fn ask<R: Runtime>(window: &WebviewWindow<R>, title: String, message: String) -> bool {
    let replace = crate::i18n::tr("dialog.replace");
    let cancel = crate::i18n::tr("dialog.cancel");
    let choice = window
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            replace.clone(),
            cancel,
        ))
        .parent(window)
        .blocking_show_with_result();
    choice == MessageDialogResult::Custom(replace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::tests::temp_dir;
    use std::path::PathBuf;

    #[test]
    fn only_files_the_dialog_did_not_ask_about_are_asked_about() {
        let dir = temp_dir("replace");
        let at = |n: &str| dir.join(n);
        for n in ["Pilot.json", "Pilot - Topsheet.csv", "Pilot - Detail.csv"] {
            std::fs::write(at(n), "someone's").unwrap();
        }
        let ask = |picked: &str, out: &[&str]| {
            let out: Vec<PathBuf> = out.iter().map(|n| at(n)).collect();
            unasked(&at(picked), out.iter().map(PathBuf::as_path))
        };
        // Typed whole: the dialog asked.
        assert!(ask("Pilot.json", &["Pilot.json"]).is_empty());
        // The extension added afterwards: it didn't.
        assert_eq!(ask("Pilot", &["Pilot.json"]), ["Pilot.json"]);
        // Nothing there: nothing to ask.
        assert!(ask("New", &["New.json"]).is_empty());
        // A file per table: only those there.
        let tables = [
            "Pilot - Topsheet.csv",
            "Pilot - Accounts.csv",
            "Pilot - Detail.csv",
        ];
        assert_eq!(
            ask("Pilot.csv", &tables),
            ["Pilot - Topsheet.csv", "Pilot - Detail.csv"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_counts_wherever_it_leads() {
        let dir = temp_dir("replace-link");
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("Pilot.json")).unwrap();
        let out = dir.join("Pilot.json");
        assert_eq!(unasked(&dir.join("Pilot"), [out.as_path()]), ["Pilot.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_question_names_the_files() {
        let names = |n: usize| (1..=n).map(|i| format!("f{i}.csv")).collect::<Vec<_>>();
        assert!(question(&names(1)).contains("f1.csv"));
        let many = question(&names(9));
        assert!(many.contains('9') && many.contains("f5.csv") && !many.contains("f6.csv"));
    }

    /// Backing out of a question answers with its second button, so that one
    /// is Cancel ([`ask`]). It is asked in this one place, the right way round.
    #[test]
    fn backing_out_never_replaces() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Not written whole, or it would find itself.
        let call = ["OkCancel", "Custom("].concat();
        let mut found = Vec::new();
        let mut dirs = vec![src];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    for (i, _) in text.match_indices(&call) {
                        let args: String = text[i + call.len()..]
                            .chars()
                            .take_while(|c| *c != ')')
                            .filter(|c| !c.is_whitespace())
                            .take(40)
                            .collect();
                        let name = p.file_name().unwrap().to_string_lossy().into_owned();
                        found.push((name, args));
                    }
                }
            }
        }
        assert_eq!(found, [("replace.rs".into(), "replace.clone(".to_string())]);
    }

    /// Every save through the dialog asks. (A review file is saved under
    /// exactly the name picked, with nothing added.)
    #[test]
    fn every_save_dialog_is_followed_by_the_question() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut seen = 0;
        for e in std::fs::read_dir(src).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if p.extension().is_none_or(|e| e != "rs") || name == "replace.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let dialogs = text.matches("blocking_save_file()").count();
            let asks = text.matches("may_replace(").count();
            seen += dialogs;
            let want = if name == "review.rs" { 0 } else { dialogs };
            assert_eq!(
                asks, want,
                "{name}: {dialogs} Save dialog(s), {asks} question(s)"
            );
        }
        assert!(seen >= 8, "the sources weren't read ({seen})");
    }
}
