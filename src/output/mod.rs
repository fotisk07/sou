mod archive;
pub use archive::archive;
mod pdf;
mod text;
mod xlsx;

pub use text::{format_ledger, format_recurring};

use rust_decimal::Decimal;
use sou::models::JournalMetadata;
use sou::queries::{AccountReport, Statement};
use std::io::{IsTerminal, Write};

#[derive(Clone, Copy, clap::ValueEnum, Default)]
pub(crate) enum ReportFormat {
    #[default]
    Text,
    Xlsx,
    Pdf,
}

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Account,
    Subtotal,
    Direct,
    Result,
}

struct ReportRow {
    name: String,
    depth: usize,
    kind: RowKind,
    amounts: Vec<Decimal>,
}

impl ReportRow {
    // Display equity as a heading only: its balance closes the report as Net Worth.
    fn heading_only(&self) -> bool {
        self.depth == 0 && self.name == "Equity"
    }

    fn root(name: &str, kind: RowKind, amounts: impl Iterator<Item = Decimal>) -> Self {
        Self {
            name: name.into(),
            depth: 0,
            kind,
            amounts: amounts.collect(),
        }
    }
}

struct Report {
    title: &'static str,
    period: String,
    columns: Vec<String>,
    has_total_column: bool,
    rows: Vec<ReportRow>,
}

impl Report {
    // Text and PDF show section totals below their details; exports keep tree order.
    fn sections(&self) -> impl Iterator<Item = (&ReportRow, &[ReportRow])> {
        self.rows
            .chunk_by(|_, next| next.depth > 0)
            .map(|section| (&section[0], &section[1..]))
            .filter(|(root, children)| !root.heading_only() || !children.is_empty())
    }
}

// Columns share a preorder account tree. Keep ancestors of active children,
// even if those children's amounts cancel in every column.
fn select_rows(columns: &[(String, AccountReport)], depth: usize) -> Vec<ReportRow> {
    let source = &columns[0].1.rows;
    let values = |index: usize| columns.iter().map(move |(_, report)| &report.rows[index]);
    let mut kinds = vec![None; source.len()];
    let mut parents = Vec::new();
    for (index, row) in source.iter().enumerate() {
        parents.truncate(row.depth);
        if row.depth == 0 {
            kinds[index] = Some(RowKind::Subtotal);
        } else if values(index).any(|r| !r.amount.is_zero() || !r.direct.is_zero()) {
            kinds[index] = Some(RowKind::Account);
            for &parent in &parents {
                kinds[parent] = Some(RowKind::Subtotal);
            }
        }
        parents.push(index);
    }
    let mut rows = Vec::new();
    for (index, row) in source.iter().enumerate() {
        let Some(mut kind) = kinds[index] else {
            continue;
        };
        if row.depth > depth {
            continue;
        }
        // A collapsed account shows its full balance without a separate direct row.
        if row.depth == depth && depth > 0 {
            kind = RowKind::Account;
        }
        rows.push(ReportRow {
            name: row.account.clone(),
            depth: row.depth,
            kind,
            amounts: values(index).map(|r| r.amount).collect(),
        });
        if row.depth > 0 && kind == RowKind::Subtotal && values(index).any(|r| !r.direct.is_zero())
        {
            rows.push(ReportRow {
                name: "(direct)".into(),
                depth: row.depth + 1,
                kind: RowKind::Direct,
                amounts: values(index).map(|r| r.direct).collect(),
            });
        }
    }
    rows
}

fn build_report(
    columns: &[(String, AccountReport)],
    metadata: &JournalMetadata,
    depth: usize,
) -> Report {
    let last = &columns.last().expect("at least one report column").1;
    let range = last.range;
    let mut rows = select_rows(columns, depth);
    let (title, period) = match last.statement {
        Statement::Pnl => {
            let totals = columns.iter().map(|(_, report)| report.net_result);
            rows.push(ReportRow::root("Net Result", RowKind::Result, totals));
            ("Profit and Loss", text::format_period(range, metadata.year))
        }
        Statement::Bs => {
            // Equity is already assets less liabilities, including the net result.
            let equity = rows
                .iter()
                .find(|row| row.depth == 0 && row.name == "Equity")
                .expect("built-in equity account");
            rows.push(ReportRow::root(
                "Net Worth",
                RowKind::Result,
                equity.amounts.iter().copied(),
            ));
            let at = range
                .to
                .map(|date| date.strftime("%d %b %Y").to_string())
                .unwrap_or_else(|| format!("31 Dec {:04}", metadata.year));
            let prefix = if columns.len() > 1 {
                "Snapshots through"
            } else {
                "As of"
            };
            ("Balance Sheet", format!("{prefix} {at}"))
        }
    };
    Report {
        title,
        period,
        has_total_column: last.statement == Statement::Pnl && columns.len() > 1,
        columns: columns.iter().map(|(label, _)| label.clone()).collect(),
        rows,
    }
}

pub fn statement(
    columns: &[(String, AccountReport)],
    metadata: &JournalMetadata,
    depth: usize,
    format: ReportFormat,
) -> Result<Option<String>, String> {
    let report = build_report(columns, metadata, depth);
    let extension = match format {
        ReportFormat::Text => return Ok(Some(text::report(&report, depth))),
        ReportFormat::Xlsx => "xlsx",
        ReportFormat::Pdf => "pdf",
    };
    if std::io::stdout().is_terminal() {
        return Err(format!(
            "redirect binary output to a file, e.g. sou pnl --format {extension} > pnl.{extension}"
        ));
    }
    let bytes = match format {
        ReportFormat::Pdf => {
            pdf::document(std::slice::from_ref(&report), metadata, report.title, "")
        }
        _ => xlsx::report(&report, metadata).map_err(|error| error.to_string()),
    }
    .map_err(|error| format!("failed exporting report: {error}"))?;
    std::io::stdout()
        .lock()
        .write_all(&bytes)
        .map_err(|error| format!("failed writing {extension}: {error}"))?;
    Ok(None)
}
