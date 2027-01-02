//! Paint the shared terminal's cells. Cell widths are supplied by the host,
//! including zero-width marks and wide characters. The viewer never parses VT.
use super::*;
use gpui_kit::component::ActiveTheme;
use muster_proto::v1::{TerminalLine, TerminalTheme};
use muster_terminal::grid::{self, Style};

const ANSI: [u32; 16] = [
    0x152529, 0xd34948, 0x38975a, 0xc28a30, 0x4c84cb, 0xb260be, 0x319a9d, 0xd6dfdf, 0x718689,
    0xff7770, 0x8fda9b, 0xf8d879, 0x8dbeff, 0xea9ff1, 0x77dfdc, 0xf2fcfa,
];

fn rgb_value(value: u32, default: u32) -> u32 {
    if value >> 24 == 1 {
        value & 0xffffff
    } else {
        default
    }
}
fn color(theme: &TerminalTheme, value: u32, default: u32, bold: bool) -> u32 {
    if value >> 24 != 2 {
        return rgb_value(value, default);
    }
    let mut i = value & 255;
    if bold && theme.bold_is_bright && i < 8 {
        i += 8;
    }
    match i {
        0..16 => rgb_value(
            theme.palette.get(i as usize).copied().unwrap_or(0),
            ANSI[i as usize],
        ),
        16..232 => {
            let n = i - 16;
            let component = |v: u32| if v == 0 { 0 } else { 55 + 40 * v };
            component(n / 36) << 16 | component(n / 6 % 6) << 8 | component(n % 6)
        }
        _ => (8 + (i - 232) * 10) * 0x010101,
    }
}

#[derive(Debug)]
struct Span {
    start: u32,
    cells: u32,
    style: Style,
    text: String,
    cursor: bool,
}

// The cursor is a character index, even on a sparse or space-trimmed row.
fn spans(line: &TerminalLine, cols: u32, cursor: Option<u32>) -> Vec<Span> {
    let mut out = Vec::<Span>::new();
    let mut styles = grid::decode_styles(&line.styles)
        .into_iter()
        .flat_map(|r| std::iter::repeat_n(r.style, r.len as usize))
        .fuse();
    let mut text = line.text.chars();
    let mut x = 0;
    for i in 0..line.text.len().saturating_add(cols as usize) {
        let c = text.next();
        let style = styles.next();
        let here = cursor == Some(i as u32);
        if c.is_none() && style.is_none() && cursor.is_none_or(|at| at < i as u32) {
            break;
        }
        let ch = c.filter(|c| !c.is_control()).unwrap_or(' ');
        let width = line.cell_widths.get(i).copied().unwrap_or(1).min(2) as u32;
        if width == 0 {
            if let Some(span) = out.last_mut() {
                span.text.push(ch);
                span.cursor |= here;
            }
            continue;
        }
        if x >= cols || width > cols - x {
            break;
        }
        let style = style.unwrap_or_default();
        if width == 1
            && ch.is_ascii()
            && !here
            && let Some(last) = out.last_mut()
            && last.style == style
            && !last.cursor
            && last.cells as usize == last.text.len()
            && last.text.is_ascii()
        {
            last.cells += 1;
            last.text.push(ch);
        } else {
            out.push(Span {
                start: x,
                cells: width,
                style,
                text: ch.to_string(),
                cursor: here,
            });
        }
        x += width;
    }
    out
}

#[derive(Default)]
pub(super) struct Surface {
    pub fit: Cell<(u32, u32)>,
    pub geometry: Cell<Option<selection::Geometry>>,
}
pub(super) fn paint(
    term: &app::TerminalView,
    bounds: Bounds<Pixels>,
    surface: &Surface,
    selected: selection::Selection,
    show_cursor: bool,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let empty = TerminalTheme::default();
    let theme = term.theme.as_ref().unwrap_or(&empty);
    let background = rgb_value(theme.background, ANSI[0]);
    let foreground = rgb_value(theme.foreground, ANSI[15]);
    let cursor_color = rgb_value(theme.cursor, foreground);
    window.paint_quad(fill(bounds, rgb(background)));
    let nominal = if theme.font_size.is_finite() && theme.font_size > 0.0 {
        theme.font_size.clamp(9., 24.)
    } else {
        14.
    };
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    surface.fit.set((
        (width / (nominal * 0.61)).floor() as u32,
        (height / (nominal * 1.35)).floor() as u32,
    ));
    let cols = term.cols.max(1);
    let font_size = nominal
        .min(width / (0.61 * cols as f32))
        .min(height / (1.35 * term.rows.max(1) as f32))
        .max(1.);
    let cw = font_size * 0.61;
    let lh = font_size * 1.35;
    surface.geometry.set(Some(selection::Geometry {
        origin: bounds.origin,
        cw,
        lh,
        cols: cols.min(4096),
        rows: term.rows.min(4096),
    }));
    let family = if theme.font_family.is_empty() {
        cx.theme().mono_font_family.clone()
    } else {
        theme.font_family.clone().into()
    };
    let draw_cursor = show_cursor && !term.cursor_hidden && !term.ended;
    // The IME stays at the insertion cell even while the cursor blinks off.
    // cursor_x is a character offset, not a cell offset.
    let widths = term
        .lines
        .iter()
        .find(|l| l.index == term.cursor_y)
        .map(|l| l.cell_widths.as_slice())
        .unwrap_or_default();
    let column = (0..term.cursor_x.min(4096) as usize)
        .map(|i| u32::from(widths.get(i).copied().unwrap_or(1).min(2)))
        .sum::<u32>()
        .min(cols - 1);
    let row = term.cursor_y.min(term.rows.saturating_sub(1));
    let caret = Bounds::new(
        bounds.origin + point(px(column as f32 * cw), px(row as f32 * lh)),
        size(px(cw), px(lh)),
    );
    let blank = TerminalLine {
        index: term.cursor_y,
        ..Default::default()
    };
    let missing = draw_cursor && !term.lines.iter().any(|l| l.index == term.cursor_y);
    for line in term.lines.iter().chain(missing.then_some(&blank)) {
        let at_cursor = draw_cursor && term.cursor_y == line.index;
        if line.index >= term.rows {
            continue;
        }
        let y = px(line.index as f32 * lh);
        for span in spans(line, cols.min(4096), at_cursor.then_some(term.cursor_x)) {
            let pos = bounds.origin + point(px(span.start as f32 * cw), y);
            let size = size(px(cw * span.cells as f32), px(lh));
            let rect = Bounds::new(pos, size);
            let style = span.style;
            let has = |flag| style.flags & flag != 0;
            let bold = has(grid::FLAG_BOLD);
            let normal = if bold {
                rgb_value(theme.bold, foreground)
            } else {
                foreground
            };
            let mut fg = color(theme, style.fg, normal, bold);
            let mut bg = color(theme, style.bg, background, false);
            if has(grid::FLAG_INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if has(grid::FLAG_DIM) {
                fg = ((fg & 0xfefefe) >> 1) + ((bg & 0xfefefe) >> 1);
            }
            let block = span.cursor && !matches!(theme.cursor_shape.as_str(), "bar" | "underline");
            if block {
                bg = cursor_color;
                fg = rgb_value(theme.cursor_text, background);
            }
            if bg != background {
                window.paint_quad(fill(rect, rgb(bg)));
            }
            if span.cursor && !block {
                let mut caret = rect;
                if theme.cursor_shape == "bar" {
                    caret.size.width = px(2.);
                } else {
                    caret.origin.y += caret.size.height - px(2.);
                    caret.size.height = px(2.);
                }
                window.paint_quad(fill(caret, rgb(cursor_color)));
            }
            if span.text.trim().is_empty() && !has(grid::FLAG_UNDERLINE | grid::FLAG_STRIKE) {
                continue;
            }
            let mut font = font(family.clone());
            if bold {
                font.weight = FontWeight::BOLD;
            }
            if has(grid::FLAG_ITALIC) {
                font.style = FontStyle::Italic;
            }
            let run = TextRun {
                len: span.text.len(),
                font,
                color: rgb(fg).into(),
                background_color: None,
                underline: has(grid::FLAG_UNDERLINE).then_some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: has(grid::FLAG_STRIKE).then_some(StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
            };
            let fixed = span.text.is_ascii().then_some(px(cw));
            let shaped =
                window
                    .text_system()
                    .shape_line(span.text.into(), px(font_size), &[run], fixed);
            let _ = shaped.paint(pos, px(lh), TextAlign::Left, None, window, cx);
        }
        if let Some((start, limit)) = selected.highlight(line, cols.min(4096)) {
            let position = bounds.origin + point(px(start as f32 * cw), y);
            let bounds = Bounds::new(position, size(px((limit - start) as f32 * cw), px(lh)));
            let selection_color = rgb_value(theme.selection, 0x579def);
            window.paint_quad(fill(bounds, rgba(selection_color << 8 | 0x78)));
        }
    }
    caret
}

#[cfg(test)]
mod tests {
    use super::{Style, TerminalLine, TerminalTheme, color, grid, spans};
    #[test]
    fn projected_widths_and_styles_anchor_the_cursor_after_combining_text() {
        let bold = Style {
            flags: grid::FLAG_BOLD,
            ..Default::default()
        };
        let mut cells = vec![grid::Cell::default(); 6];
        cells[3] = grid::Cell::new('Z', bold);
        let line = TerminalLine {
            text: "界e\u{301}Z".into(),
            cell_widths: vec![2, 1, 0, 1],
            styles: grid::encode_styles(&cells),
            ..Default::default()
        };
        let runs = spans(&line, 8, Some(3));
        assert_eq!(runs[1].text, "e\u{301}");
        let cursor = runs.iter().find(|s| s.cursor).unwrap();
        assert_eq!((cursor.start, cursor.cells, cursor.style), (3, 1, bold));
        assert_eq!(spans(&line, 8, Some(6)).last().unwrap().start, 6);
        assert!(spans(&line, 1, None).is_empty());
        let theme = TerminalTheme {
            palette: vec![0x01010203],
            ..Default::default()
        };
        assert_eq!(color(&theme, 0x02000000, 0, false), 0x010203);
        assert_eq!(color(&theme, 0x020000e7, 0, false), 0xffffff);
    }
}
