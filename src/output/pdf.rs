use super::{Report, RowKind, text::format_report_amount};
use crate::models::JournalMetadata;
use genpdf::{
    Alignment, Context, Element, Margins, PageDecorator, Position, RenderResult, Size,
    elements::{Break, LinearLayout, Paragraph},
    error::{Error, ErrorKind},
    fonts::{FontCache, FontData, FontFamily},
    render::Area,
    style::{Color, Style},
};

const FONT_SIZE: u8 = 10;
const MARGIN: f64 = 20.0;
const LINE_HEIGHT: f64 = 4.2;
const INK: Color = Color::Rgb(46, 43, 38);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Heading,
    Detail,
    Subtotal,
    Result,
}

struct Row {
    label: String,
    depth: usize,
    amounts: Vec<String>,
    kind: Kind,
}

fn amount(value: rust_decimal::Decimal) -> String {
    if value.is_zero() {
        return "–".to_string();
    }
    if value.is_sign_negative() {
        return format!("({})", format_report_amount(value.abs()));
    }
    format_report_amount(value)
}

fn rows(report: &Report) -> Vec<Row> {
    let mut rows = Vec::new();
    for (root, children) in report.sections() {
        if root.kind != RowKind::Result {
            rows.push(Row {
                label: root.name.to_uppercase(),
                depth: 0,
                amounts: vec![],
                kind: Kind::Heading,
            });
        }
        for row in children.iter().chain([root]) {
            let kind = match row.kind {
                RowKind::Result => Kind::Result,
                RowKind::Subtotal => Kind::Subtotal,
                _ => Kind::Detail,
            };
            let label = if row.depth == 0 && kind == Kind::Subtotal {
                format!("Total {}", row.name)
            } else {
                row.name.clone()
            };
            rows.push(Row {
                label,
                depth: row.depth,
                amounts: row.amounts.iter().copied().map(amount).collect(),
                kind,
            });
        }
    }
    rows
}

fn width(cache: &FontCache, text: &str, style: Style) -> f64 {
    cache
        .default_font_family()
        .get(style)
        .str_width(cache, text, style.font_size())
        .into()
}

pub(super) fn report(report: &Report, metadata: &JournalMetadata) -> Result<Vec<u8>, String> {
    let font =
        |bytes: &[u8]| FontData::new(bytes.to_vec(), None).map_err(|error| error.to_string());
    let regular = font(include_bytes!(
        "../../assets/fonts/LiberationSerif-Regular.ttf"
    ))?;
    let bold = font(include_bytes!(
        "../../assets/fonts/LiberationSerif-Bold.ttf"
    ))?;
    let mut document = genpdf::Document::new(FontFamily {
        regular: regular.clone(),
        italic: regular,
        bold: bold.clone(),
        bold_italic: bold,
    });
    document.set_title(format!("{} — {}", metadata.name, report.title));
    document.set_font_size(FONT_SIZE);
    document.set_minimal_conformance();
    let rows = rows(report);
    let cache = document.font_cache();
    // Do not silently drop characters that the embedded typeface cannot render.
    for text in [&metadata.name, &metadata.currency, &report.period]
        .into_iter()
        .chain(metadata.author.iter())
        .chain(report.columns.iter())
        .chain(rows.iter().map(|row| &row.label))
    {
        for font in [
            cache.default_font_family().regular,
            cache.default_font_family().bold,
        ] {
            if let Some(character) = text
                .chars()
                .find(|&c| !c.is_control() && font.glyph_ids(cache, [c])[0] == 0)
            {
                return Err(format!(
                    "PDF font cannot render {character:?}; use XLSX or CSV for this report"
                ));
            }
        }
    }
    let bold = Style::new().with_font_size(FONT_SIZE).bold();
    // All periods share the width of the widest header or formatted value.
    let numeric = report
        .columns
        .iter()
        .chain(rows.iter().flat_map(|row| &row.amounts))
        .map(|value| width(cache, value, bold) + 6.0)
        .fold(0.0, f64::max);
    let numbers = numeric * report.columns.len() as f64;
    // Choose the smallest standard sheet that leaves readable space for accounts.
    let (paper_width, paper_height) = [(210.0, 297.0), (297.0, 210.0), (420.0, 297.0)]
        .into_iter()
        .find(|(w, _)| w - 2.0 * MARGIN - numbers >= 65.0)
        .ok_or("report is too wide for PDF; select fewer periods or use XLSX")?;
    let widths = Widths {
        account: paper_width - 2.0 * MARGIN - numbers,
        numeric,
    };
    document.set_paper_size(Size::new(paper_width, paper_height));
    document.set_page_decorator(StatementPage {
        page: 0,
        title: report.title,
        name: metadata.name.clone(),
        author: metadata.author.clone(),
        period: report.period.clone(),
        currency: metadata.currency.clone(),
        columns: report.columns.clone(),
        widths,
    });
    document.push(StatementTable {
        rows,
        widths,
        next: 0,
    });
    let mut bytes = Vec::new();
    document
        .render(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

#[derive(Clone, Copy)]
struct Widths {
    account: f64,
    numeric: f64,
}

impl Widths {
    fn print_columns(
        self,
        area: &Area,
        cache: &FontCache,
        y: f64,
        style: Style,
        values: &[String],
    ) -> Result<(), Error> {
        let mut x = self.account;
        for value in values {
            x += self.numeric;
            let pos = Position::new(x - width(cache, value, style), y);
            area.print_str(cache, pos, style, value)?;
        }
        Ok(())
    }
}

struct StatementPage {
    page: usize,
    title: &'static str,
    name: String,
    author: Option<String>,
    period: String,
    currency: String,
    columns: Vec<String>,
    widths: Widths,
}

impl PageDecorator for StatementPage {
    fn decorate_page<'a>(
        &mut self,
        context: &Context,
        mut area: Area<'a>,
        style: Style,
    ) -> Result<Area<'a>, Error> {
        self.page += 1;
        area.add_margins(Margins::all(MARGIN));
        let height: f64 = area.size().height.into();
        let page_width: f64 = area.size().width.into();
        let footer = Style::new()
            .with_font_size(8)
            .with_color(Color::Greyscale(100));
        rule(&area, height - 8.0, page_width);
        let cache = &context.font_cache;
        let baseline = height - 5.0;
        area.print_str(cache, Position::new(0, baseline), footer, self.title)?;
        let page = format!("Page {}", self.page);
        let right = page_width - width(cache, &page, footer);
        area.print_str(cache, Position::new(right, baseline), footer, page)?;
        area.set_height((height - 14.0).into());
        let mut header = LinearLayout::vertical();
        let normal = Style::new().with_font_size(FONT_SIZE).with_color(INK);
        let centered = |text: &str| Paragraph::new(text).aligned(Alignment::Center);
        header.push(centered(&self.name.to_uppercase()).styled(normal.bold()));
        if let Some(author) = &self.author {
            header.push(centered(author).styled(normal.with_color(Color::Greyscale(95))));
        }
        header.push(Break::new(0.5));
        header.push(centered(self.title).styled(normal.with_font_size(24)));
        header.push(Break::new(0.2));
        header.push(centered(&self.period).styled(normal));
        header.push(Break::new(0.5));
        header.push(
            Paragraph::new(format!("Amounts in {}", self.currency))
                .aligned(Alignment::Right)
                .styled(footer),
        );
        header.push(Break::new(0.3));
        let rendered = header.render(context, area.clone(), style)?;
        if rendered.has_more {
            return Err(Error::new(
                "report heading is too tall for the page",
                ErrorKind::InvalidData,
            ));
        }
        area.add_offset(Position::new(0, rendered.size.height));
        rule(&area, 0.0, page_width);
        area.print_str(cache, Position::new(0, 2), normal.bold(), "Account")?;
        self.widths
            .print_columns(&area, cache, 2.0, normal.bold(), &self.columns)?;
        rule(&area, 9.0, page_width);
        area.add_offset(Position::new(0, 10));
        Ok(area)
    }
}

fn rule(area: &Area<'_>, y: f64, width: f64) {
    area.draw_line(
        vec![Position::new(0, y), Position::new(width, y)],
        Style::new().with_color(Color::Rgb(170, 164, 153)),
    );
}

struct StatementTable {
    rows: Vec<Row>,
    widths: Widths,
    next: usize,
}

impl StatementTable {
    fn layout(&self, index: usize, cache: &FontCache) -> (Vec<String>, Style, f64, f64) {
        let row = &self.rows[index];
        let mut style = Style::new().with_font_size(FONT_SIZE).with_color(INK);
        if row.kind != Kind::Detail {
            style = style.bold();
        }
        let indent = (row.depth as f64 * 4.0).min(self.widths.account / 3.0);
        let available = self.widths.account - indent - 5.0;
        let mut lines = Vec::new();
        let mut line = String::new();
        // Character wrapping also handles long unbroken account names.
        for character in row.label.chars() {
            let mut candidate = line.clone();
            candidate.push(character);
            if !line.is_empty() && width(cache, &candidate, style) > available {
                lines.push(line);
                line = String::new();
            }
            line.push(character);
        }
        lines.push(line);
        let padding = match row.kind {
            Kind::Heading => 4.5,
            Kind::Result => 4.0,
            _ => 1.8,
        };
        let height = lines.len() as f64 * LINE_HEIGHT + padding;
        (lines, style, indent, height)
    }
}

impl Element for StatementTable {
    fn render(
        &mut self,
        context: &Context,
        area: Area<'_>,
        _: Style,
    ) -> Result<RenderResult, Error> {
        let available: f64 = area.size().height.into();
        let page_width: f64 = area.size().width.into();
        let mut y = 0.0;
        while self.next < self.rows.len() {
            let row = &self.rows[self.next];
            let (lines, style, indent, height) = self.layout(self.next, &context.font_cache);
            // Never leave a section heading stranded at the bottom of a page.
            let keep_next = self.rows.get(self.next + 1).is_some_and(|next| {
                row.kind == Kind::Heading
                    || (row.kind == Kind::Subtotal && next.kind == Kind::Result)
            });
            let following = if keep_next {
                self.layout(self.next + 1, &context.font_cache).3
            } else {
                0.0
            };
            if y + height + following > available {
                if y == 0.0 {
                    return Err(Error::new(
                        "account row is too tall for the PDF page",
                        ErrorKind::InvalidData,
                    ));
                }
                break;
            }
            if matches!(row.kind, Kind::Subtotal | Kind::Result) {
                rule(&area, y, page_width);
            }
            let top = y + if row.kind == Kind::Heading { 2.0 } else { 0.8 };
            for (line, label) in lines.iter().enumerate() {
                area.print_str(
                    &context.font_cache,
                    Position::new(indent, top + line as f64 * LINE_HEIGHT),
                    style,
                    label,
                )?;
            }
            self.widths
                .print_columns(&area, &context.font_cache, top, style, &row.amounts)?;
            y += height;
            if row.kind == Kind::Result {
                rule(&area, y - 0.8, page_width);
                rule(&area, y, page_width);
            }
            self.next += 1;
        }
        Ok(RenderResult {
            size: Size::new(page_width, y),
            has_more: self.next < self.rows.len(),
        })
    }
}
