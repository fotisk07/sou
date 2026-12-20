mod csv;
mod pdf;
mod text;
mod xlsx;

pub use text::{format_ledger, format_recurring};

use crate::{
    models::JournalMetadata,
    queries::{AccountReport, CF_ACTIVITIES, CfReport, Statement},
};
use rust_decimal::Decimal;
use std::io::{IsTerminal, Write};

#[derive(Clone, Copy, clap::ValueEnum, Default)]
pub(crate) enum ReportFormat {
    #[default]
    Text,
    Xlsx,
    Csv,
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
    path: String,
    depth: usize,
    kind: RowKind,
    amounts: Vec<Decimal>,
}

impl ReportRow {
    fn root(name: &str, kind: RowKind, amounts: impl Iterator<Item = Decimal>) -> Self {
        Self {
            name: name.into(),
            path: name.into(),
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
    let mut path = Vec::new();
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
        path.truncate(row.depth);
        path.push(row.account.as_str());
        rows.push(ReportRow {
            name: row.account.clone(),
            path: path.join("/"),
            depth: row.depth,
            kind,
            amounts: values(index).map(|r| r.amount).collect(),
        });
        if row.depth > 0 && kind == RowKind::Subtotal && values(index).any(|r| !r.direct.is_zero())
        {
            rows.push(ReportRow {
                name: "(direct)".into(),
                path: path.join("/"),
                depth: row.depth + 1,
                kind: RowKind::Direct,
                amounts: values(index).map(|r| r.direct).collect(),
            });
        }
    }
    rows
}

pub fn statement(
    columns: &[(String, AccountReport)],
    metadata: &JournalMetadata,
    depth: usize,
    format: ReportFormat,
) -> Result<Option<String>, String> {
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
            let totals = columns.iter().map(|(_, report)| {
                report
                    .rows
                    .iter()
                    .filter(|row| row.depth == 0 && row.account != "Assets")
                    .map(|row| row.amount)
                    .sum()
            });
            rows.push(ReportRow::root(
                "Total Liabilities and Equity",
                RowKind::Result,
                totals,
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
    let report = Report {
        title,
        period,
        has_total_column: last.statement == Statement::Pnl && columns.len() > 1,
        columns: columns.iter().map(|(label, _)| label.clone()).collect(),
        rows,
    };
    render(&report, metadata, depth, format)
}

pub fn cf(
    columns: &[(String, CfReport)],
    metadata: &JournalMetadata,
    format: ReportFormat,
) -> Result<Option<String>, String> {
    let range = columns
        .last()
        .expect("at least one cash-flow column")
        .1
        .range;
    let mut rows = Vec::new();
    for (index, (_, name)) in CF_ACTIVITIES.iter().enumerate() {
        if columns.iter().any(|(_, report)| report.active[index]) {
            let amounts = columns.iter().map(|(_, report)| report.amounts[index]);
            rows.push(ReportRow::root(name, RowKind::Subtotal, amounts));
        }
    }
    let totals = columns
        .iter()
        .map(|(_, report)| report.amounts.iter().sum());
    rows.push(ReportRow::root(
        "Net change in cash",
        RowKind::Result,
        totals,
    ));
    let report = Report {
        title: "Cash Flow Statement",
        period: text::format_period(range, metadata.year),
        columns: columns.iter().map(|(label, _)| label.clone()).collect(),
        has_total_column: columns.len() > 1,
        rows,
    };
    render(&report, metadata, 0, format)
}

fn render(
    report: &Report,
    metadata: &JournalMetadata,
    depth: usize,
    format: ReportFormat,
) -> Result<Option<String>, String> {
    let extension = match format {
        ReportFormat::Text => return Ok(Some(text::report(report, depth))),
        ReportFormat::Csv => {
            return csv::report(report)
                .map(Some)
                .map_err(|error| format!("failed exporting report: {error}"));
        }
        ReportFormat::Xlsx => "xlsx",
        ReportFormat::Pdf => "pdf",
    };
    if std::io::stdout().is_terminal() {
        return Err(format!(
            "redirect binary output to a file, e.g. sou pnl --format {extension} > pnl.{extension}"
        ));
    }
    let bytes = match format {
        ReportFormat::Pdf => pdf::report(report, metadata),
        _ => xlsx::report(report, metadata).map_err(|error| error.to_string()),
    }
    .map_err(|error| format!("failed exporting report: {error}"))?;
    std::io::stdout()
        .lock()
        .write_all(&bytes)
        .map_err(|error| format!("failed writing {extension}: {error}"))?;
    Ok(None)
}
