//! The Accessibility engine does not decide by an app's name (ADR 0343
//! D10): what differs between apps is profile data. This reads the source
//! of the engine's files and fails when production code in one of them
//! holds a provider's name as a string literal, beyond the files and
//! counts listed in `NOT_YET`.
//!
//! `NOT_YET` only shrinks. A file that loses a name must have its count
//! lowered here, so the list stays what is left to migrate; a file that
//! gains one fails.
//!
//! What is read: each line up to its `//` comment, up to the file's first
//! test module (`#[cfg(test)]` followed by `mod`). A name counts where it
//! stands alone in quotes, as in `provider == "codex"` or `"claude" =>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The engine's files and directories, relative to the crates directory.
const ENGINE: [&str; 35] = [
    "muster-agent/src/ax_engine.rs",
    "muster-agent/src/ax_engine",
    "muster-agent/src/control_guard.rs",
    "muster-agent/src/controller.rs",
    "muster-agent/src/desktop_chat",
    "muster-agent/src/local_input.rs",
    "muster-agent/src/native_approval.rs",
    "muster-agent/src/native_code_send.rs",
    "muster-agent/src/native_identity.rs",
    "muster-agent/src/native_navigation.rs",
    "muster-agent/src/native_navigation",
    "muster-agent/src/native_options.rs",
    "muster-agent/src/native_organization.rs",
    "muster-agent/src/native_scan.rs",
    "muster-agent/src/native_send.rs",
    "muster-agent/src/native_sidebar.rs",
    "muster-agent/src/native_step.rs",
    "muster-agent/src/native_tree.rs",
    "muster-agent/src/unconfirmed.rs",
    "muster-platform/src/native_chat.rs",
    "muster-platform/src/macos/ax.rs",
    "muster-platform/src/macos/ax_capture.rs",
    "muster-platform/src/macos/ax_port.rs",
    "muster-platform/src/macos/handoff.rs",
    "muster-platform/src/macos/native_app.rs",
    "muster-platform/src/macos/native_chat.rs",
    "muster-platform/src/macos/native_create.rs",
    "muster-platform/src/macos/native_create",
    "muster-platform/src/macos/native_diagnostics.rs",
    "muster-platform/src/macos/native_options.rs",
    "muster-platform/src/macos/native_organization.rs",
    "muster-platform/src/macos/native_questions.rs",
    "muster-platform/src/macos/native_queue.rs",
    "muster-platform/src/macos/navigation_restore.rs",
    "muster-platform/src/macos/session_window.rs",
];

/// Lines that still hold a provider's name, per file: not migrated yet.
const NOT_YET: [(&str, usize); 7] = [
    // The route forms of `exact_session_route` and `catalog_session_route`,
    // and `codex_thread_id`: they go with the id route (D12).
    ("muster-agent/src/native_sidebar.rs", 6),
    ("muster-agent/src/native_code_send.rs", 1),
    // Which apps queue a send made while a turn runs.
    ("muster-agent/src/native_send.rs", 1),
    // A row's URL resolver, the row key kind, the return row's trace, and
    // which apps suggest a completion. Beside these, the registry title a
    // one-window look asks for (`claude::desktop_navigation_title` in
    // `NavigationHost::sidebar`) names Claude by a module path, which this
    // test does not count: it becomes a source fact asked of the driver
    // (ADR 0341).
    ("muster-platform/src/macos/native_app.rs", 4),
    // The new-session page (plan 6.8).
    ("muster-platform/src/macos/native_create.rs", 24),
    ("muster-platform/src/macos/native_create/codex_picker.rs", 2),
    // The return row read from Claude's registry (`claude_return_row`):
    // it becomes a source fact asked of the driver (ADR 0341).
    ("muster-platform/src/macos/navigation_restore.rs", 1),
];

/// Lines where a name is a word an app shows, not a decision by app: the
/// words of a prompt field's label in `PROMPT_HINTS`.
const WORDS: [(&str, usize); 1] = [("muster-agent/src/desktop_chat/conversation.rs", 1)];

fn sources(root: &Path, relative: &str, into: &mut Vec<(String, PathBuf)>) {
    let path = root.join(relative);
    if path.is_file() {
        into.push((relative.to_owned(), path));
        return;
    }
    let entries = std::fs::read_dir(&path)
        .unwrap_or_else(|error| panic!("{relative} is listed and cannot be read: {error}"));
    for entry in entries {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let child = format!("{relative}/{name}");
        if root.join(&child).is_dir() || name.ends_with(".rs") {
            sources(root, &child, into);
        }
    }
}

/// The lines of `source` that hold one of `names` in quotes, in production
/// code.
fn named(source: &str, names: &[String]) -> usize {
    let mut lines = source.lines().peekable();
    let mut count = 0;
    while let Some(line) = lines.next() {
        let next = lines.peek().map_or("", |next| next.trim_start());
        if line.trim() == "#[cfg(test)]" && (next.starts_with("mod ") || next.contains(" mod ")) {
            break;
        }
        let code = line.split("//").next().unwrap_or("");
        if names.iter().any(|name| code.contains(name.as_str())) {
            count += 1;
        }
    }
    count
}

#[test]
fn the_engine_names_no_provider_beyond_what_is_listed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let names: Vec<String> = muster_agent::profile::APPS
        .iter()
        .map(|app| format!("{:?}", app.provider()))
        .collect();
    assert!(names.contains(&"\"claude\"".to_owned()), "{names:?}");
    let mut files = Vec::new();
    for relative in ENGINE {
        sources(root, relative, &mut files);
    }
    let found: BTreeMap<String, usize> = files
        .iter()
        .map(|(relative, path)| {
            let source = std::fs::read_to_string(path).unwrap();
            (relative.clone(), named(&source, &names))
        })
        .filter(|(_, count)| *count > 0)
        .collect();
    let listed: BTreeMap<String, usize> = NOT_YET
        .iter()
        .chain(&WORDS)
        .map(|(file, count)| ((*file).to_owned(), *count))
        .collect();
    assert_eq!(
        found, listed,
        "lines that hold a provider's name in the engine's production code (left) \
         against the list in this test (right): state the difference in the app's \
         profile, or lower the count of a file that was migrated"
    );
}

#[test]
fn only_production_code_before_the_first_test_module_is_read() {
    let names = ["\"codex\"".to_owned()];
    let source = r#"
fn a(provider: &str) -> bool {
    provider == "codex" // "codex" again, in a comment
}
// if provider == "codex" {}
#[cfg(test)]
fn helper() {
    let _ = "codex";
}
#[cfg(test)]
mod tests {
    const P: &str = "codex";
}
"#;
    assert_eq!(named(source, &names), 2);
    assert_eq!(named("let codex = \"codex-thread\";", &names), 0);
}
