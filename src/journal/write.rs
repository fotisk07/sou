use crate::models::{Journal, Posting};
use std::io::{self, Write};
use std::path::Path;
use tempfile::NamedTempFile;

fn write_postings(out: &mut impl Write, postings: &[Posting]) -> io::Result<()> {
    for posting in postings {
        writeln!(out, "  {}  {:.2}", posting.account, posting.amount)?;
    }
    Ok(())
}

fn write_contents(out: &mut impl Write, journal: &Journal) -> io::Result<()> {
    let meta = &journal.metadata;
    writeln!(out, "[JOURNAL]\n\nname: {}", meta.name)?;
    writeln!(
        out,
        "author: {}",
        meta.author.as_deref().unwrap_or_default()
    )?;
    writeln!(out, "year: {}\ncurrency: {}\n", meta.year, meta.currency)?;
    writeln!(out, "[ACCOUNTS]\n")?;
    write!(out, "{}", journal.accounts.indented())?;

    if journal.sections.aliases {
        writeln!(out, "\n[ALIASES]\n")?;
        for alias in &journal.aliases {
            writeln!(out, "{} = {}", alias.name, alias.account)?;
        }
    }
    if journal.sections.cashflow {
        writeln!(out, "\n[CASHFLOW]")?;
        if !journal.cashflow.is_empty() {
            writeln!(out)?;
        }
        for mapping in &journal.cashflow {
            writeln!(out, "{} = {}", mapping.role, mapping.account)?;
        }
    }
    if journal.sections.recurring {
        writeln!(out, "\n[RECURRING]")?;
        for template in &journal.recurring_transactions {
            writeln!(
                out,
                "\n{} {} {}",
                template.frequency, template.start_date, template.description
            )?;
            writeln!(out, "  next: {}", template.next_date)?;
            write_postings(out, &template.postings)?;
        }
    }
    writeln!(out, "\n[TRANSACTIONS]\n")?;
    for (index, entry) in journal.transactions.iter().enumerate() {
        if index > 0 {
            writeln!(out)?;
        }
        writeln!(out, "{} {}", entry.date, entry.description)?;
        for annotation in &entry.cashflow {
            writeln!(
                out,
                "  ; cashflow: {} {:.2}",
                annotation.role, annotation.amount
            )?;
        }
        write_postings(out, &entry.postings)?;
    }
    Ok(())
}

pub fn write_journal(path: &str, journal: &Journal) -> Result<(), String> {
    journal_file(path, journal)
        .and_then(|file| file.persist(path).map_err(|error| error.error))
        .map(|_| ())
        .map_err(|error| format!("failed saving: {error}"))
}

pub fn create_journal(path: &str, journal: &Journal) -> io::Result<()> {
    journal_file(path, journal)?
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

fn journal_file(path: &str, journal: &Journal) -> io::Result<NamedTempFile> {
    let directory = Path::new(path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = NamedTempFile::new_in(directory)?;
    let mut out = io::BufWriter::new(&mut file);
    write_contents(&mut out, journal)?;
    out.flush()?;
    drop(out);
    file.as_file().sync_all()?;
    Ok(file)
}
