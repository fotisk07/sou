use super::{Report, ReportRow, RowKind, text::format_report_amount};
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
    style.str_width(cache, text).into()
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
    let face = cache.get_rt_font(cache.default_font_family().regular);
    let labels = tables
        .iter()
        .flat_map(|t| &t.rows)
        .map(|row| row.name.as_str());
    if let Some(ch) = [name.as_str(), notes]
        .into_iter()
        .chain(labels)
        .flat_map(str::chars)
        .find(|&c| !c.is_control() && face.glyph(c).id().0 == 0)
    {
        return Err(format!("PDF font cannot render {ch:?}"));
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

fn row_style(row: &ReportRow<String>) -> (Style, f64) {
    match row.kind {
        RowKind::Heading => (style(9, GREEN).bold(), 5.0),
        RowKind::Result => (style(11, GREEN).bold(), 7.0),
        RowKind::Subtotal if row.depth == 0 => (style(10, INK).bold(), 2.7),
        _ => (style(10, if row.depth > 1 { MUTED } else { INK }), 2.7),
    }
}

// Account names can be a single long word. Split only when the label doesn't fit.
fn wrap<'a>(cache: &FontCache, font: Style, label: &'a str, limit: f64) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut start = 0;
    if width(cache, label, font) > limit {
        for (i, ch) in label.char_indices() {
            if width(cache, &label[start..i + ch.len_utf8()], font) > limit {
                lines.push(&label[start..i]);
                start = i;
            }
        }
    }
    lines.push(&label[start..]);
    lines
}

struct Table {
    name: &'static str,
    title: Style,
    period: String,
    currency: String,
    columns: Vec<String>,
    numeric: f64,
    rows: Vec<ReportRow<String>>,
    next: usize,
}

impl Table {
    fn new(report: &Report, cache: &FontCache, title: Style, currency: &str) -> Self {
        let rows = report.display_rows(false, |value| {
            if value.is_zero() {
                "–".into()
            } else {
                format_report_amount(value)
            }
        });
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
        let print_cell = |i: usize, y, font, text: &str| {
            let x = account + numeric * (i + 1) as f64 - width(cache, text, font);
            area.print_str(cache, Position::new(x, y), font, text)
        };
        area.print_str(cache, Position::new(0, 0), self.title, self.name)?;
        area.print_str(cache, Position::new(0, 12), style(11, MUTED), &self.period)?;
        let mut y = 26.0;
        area.print_str(cache, Position::new(0, y), style(9, MUTED), &self.currency)?;
        for (i, column) in self.columns.iter().enumerate() {
            let last = i + 1 == self.columns.len();
            let font = style(9, if last { GREEN } else { INK }).bold();
            for (j, s) in column.lines().rev().enumerate() {
                print_cell(i, y - 4.0 * j as f64, font, s)?;
            }
        }
        y += 6.0;
        rule(&area, y, MUTED);
        let start = self.next;
        while let Some(row) = self.rows.get(self.next) {
            let heading = row.kind == RowKind::Heading;
            let result = row.kind == RowKind::Result;
            let (font, padding) = row_style(row);
            let indent = (row.depth as f64 * 4.0).min(account / 3.0);
            let lines = wrap(cache, font, &row.name, account - indent - 3.0);
            let height = 4.2 * lines.len() as f64 + padding;
            // Keep headings with their first row and the final total with the result.
            let before_result = self.next + 2 == self.rows.len();
            let reserve = if heading || before_result { 12.0 } else { 0.0 };
            if y + height + reserve > available {
                if start == self.next {
                    return Err(Error::new(
                        "account row is too tall for the PDF page",
                        ErrorKind::InvalidData,
                    ));
                }
                break;
            }
            if result {
                rule(&area, y, GREEN);
            } else if row.depth == 0 && row.kind == RowKind::Subtotal {
                rule(&area, y, Color::Rgb(181, 196, 194));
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
                let bold = i + 1 == row.amounts.len() && row.depth <= 1;
                print_cell(i, top, if bold { font.bold() } else { font }, value)?;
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
