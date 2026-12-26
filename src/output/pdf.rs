use super::{Report, RowKind, text::format_report_amount};
use genpdf::{
    Context, Document, Element, Margins, PageDecorator, Position, RenderResult, Size,
    elements::{Break, PageBreak, Paragraph},
    error::{Error, ErrorKind},
    fonts::{FontCache, FontData, FontFamily},
    render::Area,
    style::{Color, Style},
};
use sou::models::JournalMetadata;

const MARGIN: f64 = 18.0;
const INK: Color = Color::Rgb(23, 41, 44);
const GREEN: Color = Color::Rgb(19, 88, 79);
const MUTED: Color = Color::Rgb(70, 91, 96);

fn font(regular: &[u8], bold: &[u8]) -> Result<FontFamily<FontData>, String> {
    let load = |bytes: &[u8]| FontData::new(bytes.to_vec(), None).map_err(|e| e.to_string());
    let regular = load(regular)?;
    let bold = load(bold)?;
    Ok(FontFamily {
        regular: regular.clone(),
        italic: regular,
        bold: bold.clone(),
        bold_italic: bold,
    })
}

fn style(size: u8, color: Color) -> Style {
    Style::new().with_font_size(size).with_color(color)
}

fn width(cache: &FontCache, text: &str, style: Style) -> f64 {
    style
        .font_family(cache)
        .get(style)
        .str_width(cache, text, style.font_size())
        .into()
}

pub(super) fn document(
    reports: &[Report],
    metadata: &JournalMetadata,
    label: &str,
    notes: &str,
) -> Result<Vec<u8>, String> {
    let mut doc = Document::new(font(
        include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf"),
        include_bytes!("../../assets/fonts/LiberationSans-Bold.ttf"),
    )?);
    let serif = doc.add_font_family(font(
        include_bytes!("../../assets/fonts/LiberationSerif-Regular.ttf"),
        include_bytes!("../../assets/fonts/LiberationSerif-Bold.ttf"),
    )?);
    let title = style(25, INK).with_font_family(serif);
    let mut name = metadata.name.clone();
    if let Some(author) = &metadata.author {
        name.push_str(&format!(" / {author}"));
    }
    doc.set_title(format!("{name} - {label} - {}", reports[0].period));
    doc.set_minimal_conformance();
    doc.set_font_size(10);
    let cache = doc.font_cache();
    let tables: Vec<_> = reports
        .iter()
        .map(|report| Table::new(report, cache, title, &metadata.currency))
        .collect();
    // Never silently omit unsupported characters from an archived statement.
    for text in [name.as_str(), notes].into_iter().chain(
        tables
            .iter()
            .flat_map(|t| t.rows.iter().map(|row| row.label.as_str())),
    ) {
        if let Some(ch) = text.chars().find(|&c| {
            !c.is_control() && cache.default_font_family().regular.glyph_ids(cache, [c])[0] == 0
        }) {
            return Err(format!("PDF font cannot render {ch:?}"));
        }
    }
    let numbers = tables
        .iter()
        .map(|t| t.numeric * t.columns.len() as f64)
        .fold(0.0, f64::max);
    let (w, h) = [(210.0, 297.0), (297.0, 210.0), (420.0, 297.0)]
        .into_iter()
        .find(|(w, _)| w - 2.0 * MARGIN - numbers >= 55.0)
        .ok_or("report is too wide for PDF; select fewer periods or use XLSX")?;
    doc.set_paper_size(Size::new(w, h));
    doc.set_page_decorator(Page {
        name,
        label: label.into(),
        period: reports[0].period.clone(),
        number: 0,
    });
    for (i, table) in tables.into_iter().enumerate() {
        if i > 0 {
            doc.push(PageBreak::new());
        }
        doc.push(table);
    }
    if !notes.is_empty() {
        doc.push(PageBreak::new());
        doc.push(Paragraph::new("Notes to the financial statements").styled(title));
        doc.push(Break::new(1.0));
        for line in notes.lines() {
            if line.is_empty() {
                doc.push(Break::new(0.6));
            } else if let Some(heading) = line.trim_start_matches('#').strip_prefix(' ') {
                doc.push(
                    Paragraph::new(heading).styled(style(14, GREEN).with_font_family(serif).bold()),
                );
                doc.push(Break::new(0.35));
            } else {
                doc.push(Paragraph::new(line).styled(style(11, INK).with_line_spacing(1.3)));
            }
        }
    }
    let mut bytes = Vec::new();
    doc.render(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn rule(area: &Area, y: f64, color: Color) {
    area.draw_line(
        vec![Position::new(0, y), Position::new(area.size().width, y)],
        Style::new().with_color(color),
    );
}

struct Page {
    name: String,
    label: String,
    period: String,
    number: usize,
}

impl PageDecorator for Page {
    fn decorate_page<'a>(
        &mut self,
        context: &Context,
        mut area: Area<'a>,
        _: Style,
    ) -> Result<Area<'a>, Error> {
        self.number += 1;
        area.add_margins(Margins::all(MARGIN));
        let w: f64 = area.size().width.into();
        let h: f64 = area.size().height.into();
        let cache = &context.font_cache;
        let foot = style(8, MUTED);
        rule(&area, h - 7.0, MUTED);
        area.print_str(cache, Position::new(0, h - 4.0), foot, &self.period)?;
        let page = format!("Page {}", self.number);
        area.print_str(
            cache,
            Position::new(w - width(cache, &page, foot), h - 4.0),
            foot,
            page,
        )?;
        area.set_height((h - 12.0).into());
        let tag = style(9, GREEN).bold();
        let right = w - width(cache, &self.label, tag);
        area.print_str(cache, Position::new(right, 0), tag, &self.label)?;
        let mut left = area.clone();
        left.set_width((right - 4.0).into());
        let name = Paragraph::new(&self.name)
            .styled(style(10, GREEN).bold())
            .render(context, left, Style::new())?;
        let height: f64 = name.size.height.into();
        rule(&area, height + 3.0, GREEN);
        area.add_offset(Position::new(0, height + 10.0));
        Ok(area)
    }
}

struct Row {
    label: String,
    depth: usize,
    amounts: Vec<String>,
    kind: RowKind,
}

struct Table {
    name: &'static str,
    title: Style,
    period: String,
    currency: String,
    columns: Vec<String>,
    numeric: f64,
    rows: Vec<Row>,
    next: usize,
}

impl Table {
    fn new(report: &Report, cache: &FontCache, title: Style, currency: &str) -> Self {
        let mut rows = Vec::new();
        for (root, children) in report.sections() {
            if root.kind != RowKind::Result && !children.is_empty() {
                rows.push(Row {
                    label: root.name.to_uppercase(),
                    depth: 0,
                    amounts: vec![],
                    kind: RowKind::Account,
                });
            }
            for row in children
                .iter()
                .chain((!root.heading_only()).then_some(root))
            {
                let label = if row.depth == 0 && row.kind == RowKind::Subtotal {
                    format!("Total {}", row.name)
                } else {
                    row.name.clone()
                };
                let amounts = row
                    .amounts
                    .iter()
                    .map(|&v| {
                        if v.is_zero() {
                            "–".into()
                        } else {
                            format_report_amount(v)
                        }
                    })
                    .collect();
                rows.push(Row {
                    label,
                    depth: row.depth,
                    amounts,
                    kind: row.kind,
                });
            }
        }
        let numeric = report
            .columns
            .iter()
            .flat_map(|s| s.lines())
            .map(|s| width(cache, s, style(9, INK).bold()))
            .chain(
                rows.iter()
                    .flat_map(|row| &row.amounts)
                    .map(|s| width(cache, s, style(11, INK).bold())),
            )
            .fold(0.0, f64::max)
            + 3.5;
        Self {
            name: report.title,
            title,
            period: report.period.clone(),
            currency: format!("Amounts in {currency}"),
            columns: report.columns.clone(),
            numeric,
            rows,
            next: 0,
        }
    }
}

impl Element for Table {
    fn render(&mut self, context: &Context, area: Area, _: Style) -> Result<RenderResult, Error> {
        let cache = &context.font_cache;
        let w: f64 = area.size().width.into();
        let available: f64 = area.size().height.into();
        let numeric = ((w - 65.0) / self.columns.len() as f64)
            .min(36.0)
            .max(self.numeric);
        let account = w - numeric * self.columns.len() as f64;
        let right = |i: usize| account + numeric * (i + 1) as f64;
        area.print_str(cache, Position::new(0, 0), self.title, self.name)?;
        area.print_str(cache, Position::new(0, 12), style(11, MUTED), &self.period)?;
        let mut y = 26.0;
        area.print_str(cache, Position::new(0, y), style(9, MUTED), &self.currency)?;
        for (i, column) in self.columns.iter().enumerate() {
            let color = if i + 1 == self.columns.len() {
                GREEN
            } else {
                INK
            };
            let font = style(9, color).bold();
            for (j, s) in column.lines().rev().enumerate() {
                area.print_str(
                    cache,
                    Position::new(right(i) - width(cache, s, font), y - 4.0 * j as f64),
                    font,
                    s,
                )?;
            }
        }
        y += 6.0;
        rule(&area, y, MUTED);
        let start = self.next;
        while let Some(row) = self.rows.get(self.next) {
            let heading = row.amounts.is_empty();
            let result = row.kind == RowKind::Result;
            let subtotal = row.depth == 0 && row.kind == RowKind::Subtotal;
            let (font, padding) = if heading {
                (style(9, GREEN).bold(), 5.0)
            } else if result {
                (style(11, GREEN).bold(), 7.0)
            } else if subtotal {
                (style(10, INK).bold(), 2.7)
            } else {
                let color = if row.depth > 1 { MUTED } else { INK };
                (style(10, color), 2.7)
            };
            let indent = (row.depth as f64 * 4.0).min(account / 3.0);
            let mut lines = vec![String::new()];
            for ch in row.label.chars() {
                let line = lines.last_mut().unwrap();
                line.push(ch);
                if width(cache, line, font) > account - indent - 3.0 {
                    line.pop();
                    lines.push(ch.to_string());
                }
            }
            let height = 4.2 * lines.len() as f64 + padding;
            let reserve = if heading
                || self
                    .rows
                    .get(self.next + 1)
                    .is_some_and(|r| r.kind == RowKind::Result)
            {
                12.0
            } else {
                0.0
            };
            if y + height + reserve > available {
                if start == self.next {
                    return Err(Error::new(
                        "account row is too tall for the PDF page",
                        ErrorKind::InvalidData,
                    ));
                }
                break;
            }
            if subtotal || result {
                rule(
                    &area,
                    y,
                    if result {
                        GREEN
                    } else {
                        Color::Rgb(181, 196, 194)
                    },
                );
            }
            let top = y + if heading || result { 3.0 } else { 1.3 };
            for (i, line) in lines.iter().enumerate() {
                area.print_str(
                    cache,
                    Position::new(indent, top + 4.2 * i as f64),
                    font,
                    line,
                )?;
            }
            for (i, value) in row.amounts.iter().enumerate() {
                let font = if i + 1 == row.amounts.len() && row.depth <= 1 {
                    font.bold()
                } else {
                    font
                };
                area.print_str(
                    cache,
                    Position::new(right(i) - width(cache, value, font), top),
                    font,
                    value,
                )?;
            }
            y += height;
            if result {
                rule(&area, y - 0.8, GREEN);
                rule(&area, y, GREEN);
            }
            self.next += 1;
        }
        Ok(RenderResult {
            size: Size::new(w, y),
            has_more: self.next < self.rows.len(),
        })
    }
}
