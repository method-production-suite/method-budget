//! A crafted file is refused, however it nests (RUSTSEC-2026-0649 and 0650).
//!
//! Here and not in method-format, because it is in the app's build that Tauri
//! turns on serde_json's `raw_value` feature. A failure isn't a failed
//! assertion: the whole test program is stopped by a stack overflow.

use method_format::{log, review};

/// The advisory's input: JSON inside JSON text, `layers` deep.
fn payload(layers: usize) -> String {
    let mut nested = "1".to_string();
    for _ in 0..layers {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    nested
}

/// Runs `f` with as little stack as the app's threads have.
fn on_a_thread(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_budget() {
    on_a_thread(|| {
        let bad = payload(400);
        for file in [
            bad.clone(),
            format!(r#"{{"format":{bad},"version":1}}"#),
            format!(
                r#"{{"format":"{}","version":{bad}}}"#,
                method_format::FORMAT_NAME
            ),
        ] {
            assert!(method_format::from_str(&file).is_err());
        }
    });
}

#[test]
fn a_change_from_a_shared_folder() {
    on_a_thread(|| {
        let change = |value: &str| {
            let hex = "0".repeat(64);
            format!(
                r#"{{"actor":"{hex}","seq":1,"deps":{{}},"lamport":1,"time":"2026-01-01T00:00:00Z","label":"x","ops":[{{"op":"set","entity":"root","field":"title","value":{value}}}]}}"#
            )
        };
        assert!(log::change_from_json(&change(&payload(400))).is_err());
    });
}

#[test]
fn a_review_file() {
    on_a_thread(|| {
        assert!(review::read(payload(400).as_bytes()).is_err());
    });
}
