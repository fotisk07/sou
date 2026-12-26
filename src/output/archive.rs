use super::{build_report, pdf};
use jiff::civil::Date;
use sou::dates::{DateRequest, PeriodBreakdown, PeriodShortcut};
use sou::{models::Journal, queries};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn section(markdown: &str, heading: &str) -> String {
    let mut lines = markdown.lines().map(str::trim);
    lines.find(|line| line.strip_prefix("# ").is_some_and(|s| s.trim() == heading));
    lines
        .take_while(|line| !line.starts_with("# "))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

pub fn archive(
    journal: &Journal,
    path: &str,
    quarter: Option<u8>,
    today: Date,
) -> Result<PathBuf, String> {
    let metadata = &journal.metadata;
    let year = metadata.year;
    let (shortcut, by, suffix) = match quarter {
        Some(q) => (
            PeriodShortcut::Quarter(Some(q)),
            PeriodBreakdown::Month,
            format!("Q{q}"),
        ),
        None => (PeriodShortcut::Year, PeriodBreakdown::Quarter, "FY".into()),
    };
    let mut label = format!("{year}-{suffix}");
    let dir = Path::new(path).with_file_name("05_Reports");
    let file = dir.join(format!("{label}_financial-report.pdf"));

    let mut range = DateRequest {
        shortcut: Some(shortcut),
        ..Default::default()
    }
    .resolve(year, today)?;
    let start = range
        .from
        .max(queries::opening_date(journal))
        .expect("quarter or year start");
    let end = range.to.expect("quarter or year end").min(today);
    if start > end {
        return Err("report period is in the future or before the journal opens".into());
    }
    if range.from != Some(start) || range.to != Some(end) {
        label.push_str(" / Partial period");
        range.from = Some(start);
        range.to = Some(end);
    }

    let pnl = queries::pnl_breakdown(journal, range, by)?;
    let mut bs = queries::bs_breakdown(journal, range, by)?;
    let opening = format!("Opening\n{}", start.strftime("%d %b %Y"));
    bs.insert(0, (opening, queries::opening_bs(journal, start)));
    let mut income = build_report(&pnl, metadata, 1);
    income.title = "Income statement";
    let mut balance = build_report(&bs, metadata, 2);
    balance.title = "Balance sheet";

    let heading = if quarter.is_some() { &suffix } else { "Annual" };
    let notes = match fs::read_to_string(dir.join("report_notes.md")) {
        Ok(text) => section(&text, heading),
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("failed reading report_notes.md: {e}")),
    };
    let bytes = pdf::document(&[income, balance], metadata, &label, &notes)?;
    save(&file, &bytes).map_err(|e| format!("failed saving {}: {e}", file.display()))?;
    Ok(file)
}

fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

#[test]
fn notes_are_scoped_to_one_period() {
    let notes = "# Q1\n\n## Rent\nPaid\n# Q2\n\n# Annual\nReview";
    assert_eq!(section(notes, "Q1"), "## Rent\nPaid");
    assert_eq!(section(notes, "Q2"), "");
    assert_eq!(section(notes, "Q3"), "");
    assert_eq!(section(notes, "Annual"), "Review");
}
