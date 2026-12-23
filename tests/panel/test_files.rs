//! A test file that no `main.rs` names is never compiled, and nobody would notice.

use std::fs;
use std::path::Path;

#[test]
fn every_test_file_is_part_of_a_program() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let folders = fs::read_dir(tests).unwrap().map(|entry| entry.unwrap().path());
    let mut files = 0;
    for folder in folders.filter(|folder| folder.join("main.rs").exists()) {
        let main = fs::read_to_string(folder.join("main.rs")).unwrap();
        for file in fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()) {
            let name = file.file_stem().unwrap().to_str().unwrap();
            if name != "main" {
                assert!(
                    main.lines().any(|line| line == format!("mod {name};")),
                    "Add `mod {name};` to {}",
                    folder.join("main.rs").display()
                );
                files += 1;
            }
        }
    }
    assert!(files > 80, "it found only {files} files");
}
