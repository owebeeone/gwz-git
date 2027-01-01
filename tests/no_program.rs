//! The crate starts no program and holds no state of the process; only its tests run Git.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, found);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            found.push(path);
        }
    }
}

#[test]
fn no_source_starts_a_program_or_keeps_state_of_the_process() {
    let mut found = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    sources(&root, &mut found);
    assert!(found.len() > 15, "{found:?}");
    for path in found {
        let text = fs::read_to_string(&path).unwrap();
        for line in text.lines().filter(|line| !line.trim().starts_with("//")) {
            // `&'static str` is no state.
            let line = line.replace("'static ", "");
            for word in [
                "process::",
                "Command::",
                "static ",
                "thread_local!",
                "set_var",
                "set_current_dir",
            ] {
                assert!(!line.contains(word), "{}: {line}", path.display());
            }
        }
    }
}
