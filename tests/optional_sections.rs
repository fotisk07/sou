use std::path::Path;
use std::process::{Command, Output};

fn run(path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sou"))
        .arg("-j")
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn succeeds(path: &Path, args: &[&str]) -> Output {
    let output = run(path, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

const MINIMAL: &str = "[JOURNAL]\nname: Test\nauthor:\nyear: 2024\ncurrency: EUR\n\n[ACCOUNTS]\nAssets\n  Bank\nExpenses\n  Food\n\n[TRANSACTIONS]\n";

#[test]
fn init_includes_all_sections_and_rewrites_preserve_empty_sections() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("journal.sou");
    succeeds(&path, &["init", "--year", "2024"]);
    let initialized = std::fs::read_to_string(&path).unwrap();
    let sections = [
        "[JOURNAL]",
        "[ACCOUNTS]",
        "[ALIASES]",
        "[CASHFLOW]",
        "[RECURRING]",
        "[TRANSACTIONS]",
    ];
    assert_eq!(
        initialized
            .lines()
            .filter(|line| line.starts_with('['))
            .collect::<Vec<_>>(),
        sections
    );
    assert!(initialized.contains("author: \n"));
    succeeds(&path, &["check"]);
    succeeds(&path, &["sort"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), initialized);
    succeeds(&path, &["recur", "list"]);
    let output = succeeds(&path, &["recur", "post", "--year"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("No recurring transactions due"));
}

#[test]
fn missing_optional_sections_only_block_commands_that_need_them() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("journal.sou");
    std::fs::write(&path, MINIMAL).unwrap();
    for args in [
        vec!["recur", "list"],
        vec!["recur", "post", "--year"],
        vec!["recur", "post", "--year", "--dry-run"],
        vec![
            "recur",
            "add",
            "Lunch",
            "Assets/Bank",
            "-10",
            "Expenses/Food",
            "10",
            "--start",
            "01-01",
        ],
    ] {
        let output = run(&path, &args);
        assert!(!output.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("require a [RECURRING] section"), "{error}");
        assert!(error.contains("before [TRANSACTIONS]"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), MINIMAL);
    }
    for args in [
        vec!["check"],
        vec!["list"],
        vec!["pnl", "--year"],
        vec!["bs", "--year"],
        vec!["ledger", "Assets/Bank", "--year"],
        vec!["sort"],
    ] {
        succeeds(&path, &args);
    }
    succeeds(
        &path,
        &[
            "post",
            "10",
            "Assets/Bank",
            "Expenses/Food",
            "Lunch",
            "--date",
            "01-01",
        ],
    );
    let saved = std::fs::read_to_string(&path).unwrap();
    for section in ["[ALIASES]", "[CASHFLOW]", "[RECURRING]"] {
        assert!(!saved.contains(section));
    }
    succeeds(&path, &["check"]);
}

#[test]
fn adding_empty_recurring_section_enables_commands_and_preserves_templates() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("journal.sou");
    std::fs::write(
        &path,
        MINIMAL.replace("[TRANSACTIONS]", "[RECURRING]\n\n[TRANSACTIONS]"),
    )
    .unwrap();
    succeeds(
        &path,
        &[
            "recur",
            "add",
            "Lunch",
            "Assets/Bank",
            "-10",
            "Expenses/Food",
            "10",
            "--start",
            "01-01",
        ],
    );
    succeeds(&path, &["check"]);
    let output = succeeds(&path, &["recur", "list"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("Lunch"));
    succeeds(&path, &["sort"]);
    succeeds(&path, &["check"]);
}

#[test]
fn placeholder_rejects_configuration_instead_of_discarding_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("journal.sou");
    let contents = MINIMAL.replace(
        "[TRANSACTIONS]",
        "[CASHFLOW]\ncash = Assets/Bank\n\n[TRANSACTIONS]",
    );
    std::fs::write(&path, &contents).unwrap();
    for args in [["check"], ["sort"]] {
        let output = run(&path, &args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("not supported yet"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
    }
}
