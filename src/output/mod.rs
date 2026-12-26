mod archive;
mod pdf;
mod text;
mod xlsx;

pub use archive::archive;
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
    Heading,
    Result,
}

struct ReportRow<T = Decimal> {
    name: String,
    depth: usize,
    kind: RowKind,
    amounts: Vec<T>,
}

impl ReportRow {
    // Equity's balance closes the report as Net Worth, so only show its heading.
    fn is_equity(&self) -> bool {
        self.depth == 0 && self.name == "Equity"
    }

    fn result(name: &str, amounts: Vec<Decimal>) -> Self {
        Self {
            name: name.into(),
            depth: 0,
            kind: RowKind::Result,
            amounts,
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
    fn sections(&self) -> impl Iterator<Item = (&ReportRow, &[ReportRow])> {
        self.rows
            .chunk_by(|_, next| next.depth > 0)
            .map(|section| (&section[0], &section[1..]))
            .filter(|(root, children)| !root.is_equity() || !children.is_empty())
    }

    // Text and PDF put totals below the details. XLSX keeps the original tree order.
    fn display_rows(
        &self,
        show_empty_headings: bool,
        format: fn(Decimal) -> String,
    ) -> Vec<ReportRow<String>> {
        let mut rows = Vec::new();
        for (root, children) in self.sections() {
            if root.kind != RowKind::Result && (show_empty_headings || !children.is_empty()) {
                rows.push(ReportRow {
                    name: root.name.to_uppercase(),
                    depth: 0,
                    kind: RowKind::Heading,
                    amounts: Vec::new(),
                });
            }
            let total = (!root.is_equity()).then_some(root);
            for row in children.iter().chain(total) {
                let name = if row.depth == 0 && row.kind == RowKind::Subtotal {
                    format!("Total {}", row.name)
                } else {
                    row.name.clone()
                };
                rows.push(ReportRow {
                    name,
                    depth: row.depth,
                    kind: row.kind,
                    amounts: row.amounts.iter().copied().map(format).collect(),
                });
            }
        }
        rows
    }
}

// Walk the shared preorder tree backwards so we know which parents have active
// children, even when their balances cancel or the children are collapsed.
fn select_rows(columns: &[(String, AccountReport)], depth: usize) -> Vec<ReportRow> {
    let mut rows = Vec::new();
    let mut next_depth = 0;
    for (index, row) in columns[0].1.rows.iter().enumerate().rev() {
        let values = || columns.iter().map(|(_, report)| &report.rows[index]);
        let has_children = next_depth > row.depth;
        if row.depth > 0
            && !has_children
            && values().all(|r| r.amount.is_zero() && r.direct.is_zero())
        {
            continue;
        }
        next_depth = row.depth;
        if row.depth > depth {
            continue;
        }
        let expanded = has_children && row.depth < depth;
        if expanded && row.depth > 0 && values().any(|r| !r.direct.is_zero()) {
            rows.push(ReportRow {
                name: "(direct)".into(),
                depth: row.depth + 1,
                kind: RowKind::Account,
                amounts: values().map(|r| r.direct).collect(),
            });
        }
        rows.push(ReportRow {
            name: row.account.clone(),
            depth: row.depth,
            kind: if expanded || row.depth == 0 {
                RowKind::Subtotal
            } else {
                RowKind::Account
            },
            amounts: values().map(|r| r.amount).collect(),
        });
    }
    rows.reverse();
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
            let totals = columns
                .iter()
                .map(|(_, report)| report.net_result)
                .collect();
            rows.push(ReportRow::result("Net Result", totals));
            ("Profit and Loss", text::format_period(range, metadata.year))
        }
        Statement::Bs => {
            let equity = rows
                .iter_mut()
                .find(|row| row.is_equity())
                .expect("built-in equity account");
            let net_worth = std::mem::take(&mut equity.amounts);
            rows.push(ReportRow::result("Net Worth", net_worth));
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
