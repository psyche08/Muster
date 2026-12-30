//! A VT screen as a grid of styled cells (§3.6.3): the byte stream of an
//! SSH session becomes the same line-oriented frames the iTerm2 source
//! produces, so one renderer draws both.

use std::collections::VecDeque;

use muster_proto::v1::terminal_input_modes::{MouseEncoding, MouseTracking};
use muster_proto::v1::{TerminalFrame, TerminalInputModes, TerminalLine};
use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

/// Colour: 0 = default, 0x01RRGGBB = rgb, 0x02000000 | index = palette.
pub type Color = u32;

pub const FLAG_BOLD: u8 = 1;
pub const FLAG_ITALIC: u8 = 2;
pub const FLAG_UNDERLINE: u8 = 4;
pub const FLAG_INVERSE: u8 = 8;
pub const FLAG_DIM: u8 = 16;
pub const FLAG_STRIKE: u8 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
    /// Combining marks drawn on `ch` (`'\0'` when unused): they take no cell.
    pub marks: [char; 2],
}

/// No combining marks.
pub const NO_MARKS: [char; 2] = ['\0'; 2];

impl Cell {
    pub fn new(ch: char, style: Style) -> Self {
        Self {
            ch,
            style,
            marks: NO_MARKS,
        }
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self::new(' ', Style::default())
    }
}

/// One run of equally styled cells, the wire form of `TerminalLine.styles`
/// (11 bytes per run: len u16, fg u32, bg u32, flags u8; big-endian).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleRun {
    pub len: u16,
    pub style: Style,
}

pub fn encode_styles(cells: &[Cell]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut runs: Vec<StyleRun> = Vec::new();
    for cell in cells {
        match runs.last_mut() {
            Some(run) if run.style == cell.style && run.len < u16::MAX => run.len += 1,
            _ => runs.push(StyleRun {
                len: 1,
                style: cell.style,
            }),
        }
    }
    // A line with only default style carries no runs at all.
    if runs.len() == 1 && runs[0].style == Style::default() {
        return out;
    }
    for run in runs {
        out.extend_from_slice(&run.len.to_be_bytes());
        out.extend_from_slice(&run.style.fg.to_be_bytes());
        out.extend_from_slice(&run.style.bg.to_be_bytes());
        out.push(run.style.flags);
    }
    out
}

/// Decode style runs for Rust display clients. Ignore a partial final run.
pub fn decode_styles(bytes: &[u8]) -> Vec<StyleRun> {
    bytes
        .chunks_exact(11)
        .map(|c| StyleRun {
            len: u16::from_be_bytes([c[0], c[1]]),
            style: Style {
                fg: u32::from_be_bytes([c[2], c[3], c[4], c[5]]),
                bg: u32::from_be_bytes([c[6], c[7], c[8], c[9]]),
                flags: c[10],
            },
        })
        .collect()
}

/// The cells a character of text takes (Unicode's East Asian Width and
/// emoji presentation, as `unicode-width` gives them): 0 for a combining mark,
/// joiner or variation selector drawn with the character before it, 2 for a
/// wide or fullwidth character or an emoji, else 1. A control character,
/// which never reaches a grid, counts as 1.
///
/// Where the table parts from the `wcwidth` programs lay text out with
/// (glibc and macOS agree), the program wins: a soft hyphen and the halfwidth
/// Hangul filler take one cell, the Hangul filler two.
pub fn char_cells(c: char) -> u8 {
    match c {
        '\u{AD}' | '\u{FFA0}' => 1,
        '\u{3164}' => 2,
        _ => c.width().map_or(1, |w| w.min(2) as u8),
    }
}

/// Whether `c` takes two cells.
pub fn is_wide(c: char) -> bool {
    char_cells(c) == 2
}

/// Whether `c` takes no cell of its own.
pub fn is_zero_width(c: char) -> bool {
    char_cells(c) == 0
}

/// The cell to the right of a wide character: it holds no text.
const WIDE_SPACER: char = '\0';

/// Whether `row[i]` is the right half of the wide character before it. A
/// spacer with no wide character before it is a blank cell of its own.
fn is_right_half(row: &[Cell], i: usize) -> bool {
    row[i].ch == WIDE_SPACER && i > 0 && row[i - 1].ch != WIDE_SPACER
}

/// A row as the wire carries it (ADR 0015): one character, one style unit and
/// one width per character, never for the right half of a wide character; a
/// cell's combining marks follow its character with width 0 and its style.
/// `text` loses its trailing blanks; the style runs cover the whole row.
fn wire_line(index: u32, row: &[Cell]) -> TerminalLine {
    let mut units = Vec::with_capacity(row.len());
    let mut widths = Vec::with_capacity(row.len());
    for i in 0..row.len() {
        if is_right_half(row, i) {
            continue;
        }
        let cell = row[i];
        let ch = if cell.ch == WIDE_SPACER { ' ' } else { cell.ch };
        units.push(Cell::new(ch, cell.style));
        let wide = i + 1 < row.len() && is_right_half(row, i + 1);
        widths.push(if wide { 2 } else { 1 });
        for mark in cell.marks.into_iter().filter(|m| *m != '\0') {
            units.push(Cell::new(mark, cell.style));
            widths.push(0);
        }
    }
    let length = units
        .iter()
        .zip(&widths)
        .rposition(|(unit, width)| unit.ch != ' ' || *width != 1)
        .map_or(0, |i| i + 1);
    widths.truncate(length);
    if widths.iter().all(|w| *w == 1) {
        widths.clear();
    }
    TerminalLine {
        index,
        text: units[..length].iter().map(|c| c.ch).collect(),
        styles: encode_styles(&units),
        cell_widths: widths,
    }
}

/// The character position (as `TerminalFrame.cursor_x` counts) of column `x`:
/// the right half of a wide character is that character.
fn char_position(row: &[Cell], x: usize) -> u32 {
    let x = if x < row.len() && is_right_half(row, x) {
        x - 1
    } else {
        x
    };
    let before: usize = (0..x.min(row.len()))
        .filter(|i| !is_right_half(row, *i))
        .map(|i| 1 + row[i].marks.iter().filter(|m| **m != '\0').count())
        .sum();
    (before + x.saturating_sub(row.len())) as u32
}

/// Blank any wide character that an edit of `row[start..end]` would cut in
/// half, so no lone half is left behind.
fn split_wide_edges(row: &mut [Cell], start: usize, end: usize) {
    for edge in [start, end] {
        if edge < row.len() && is_right_half(row, edge) {
            row[edge - 1] = Cell::new(' ', row[edge - 1].style);
            row[edge] = Cell::new(' ', row[edge].style);
        }
    }
}

#[derive(Clone)]
struct Screen {
    rows: Vec<Vec<Cell>>,
    cursor: (u16, u16),
    saved_cursor: (u16, u16),
    scroll_top: u16,
    scroll_bottom: u16,
}

impl Screen {
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            rows: (0..rows)
                .map(|_| vec![Cell::default(); cols as usize])
                .collect(),
            cursor: (0, 0),
            saved_cursor: (0, 0),
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
        }
    }

    fn resize(&mut self, cols: u16, rows: u16, scrollback: Option<&mut VecDeque<Vec<Cell>>>) {
        // Consume unused space below the cursor first. Otherwise a ConPTY
        // repaint puts rows we just archived back on the visible screen.
        let height = rows as usize;
        while self.rows.len() > height.max(self.cursor.1 as usize + 1)
            && self
                .rows
                .last()
                .is_some_and(|row| row.iter().all(|c| *c == Cell::default()))
        {
            self.rows.pop();
        }
        let shift = self
            .rows
            .len()
            .saturating_sub(height)
            .min(self.cursor.1 as usize);
        // Archive displaced rows at their original width, before clipping.
        if let Some(history) = scrollback {
            history.extend(self.rows.drain(..shift));
        } else {
            self.rows.drain(..shift);
        }
        self.rows.truncate(height);
        for row in &mut self.rows {
            split_wide_edges(row, cols as usize, cols as usize);
            row.resize(cols as usize, Cell::default());
        }
        self.rows
            .resize_with(height, || vec![Cell::default(); cols as usize]);
        for (x, y) in [&mut self.cursor, &mut self.saved_cursor] {
            *x = (*x).min(cols - 1);
            *y = y.saturating_sub(shift as u16).min(rows - 1);
        }
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
    }
}

/// The emulator. Feed bytes, take frames.
pub struct Grid {
    cols: u16,
    rows: u16,
    main: Screen,
    alt: Option<Screen>,
    pen: Style,
    dirty: Vec<bool>,
    all_dirty: bool,
    rev: u64,
    published_cursor: (u16, u16),
    published_cursor_visible: bool,
    scrollback: VecDeque<Vec<Cell>>,
    scrollback_limit: usize,
    autowrap: bool,
    origin_mode: bool,
    cursor_visible: bool,
    pending_wrap: bool,
    pub bracketed_paste: bool,
    pub app_cursor_keys: bool,
    mouse_tracking: MouseTracking,
    mouse_encoding: MouseEncoding,
    input_modes_dirty: bool,
    pub title: String,
    parser: vte::Parser,
    /// Replies the host expects (DSR, DA): the session sends them back.
    replies: Vec<u8>,
}

impl Grid {
    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            main: Screen::new(cols, rows),
            alt: None,
            pen: Style::default(),
            dirty: vec![true; rows as usize],
            all_dirty: true,
            rev: 0,
            published_cursor: (0, 0),
            published_cursor_visible: true,
            scrollback: VecDeque::new(),
            scrollback_limit: 2000,
            autowrap: true,
            origin_mode: false,
            cursor_visible: true,
            pending_wrap: false,
            bracketed_paste: false,
            app_cursor_keys: false,
            mouse_tracking: MouseTracking::Off,
            mouse_encoding: MouseEncoding::Classic,
            input_modes_dirty: false,
            title: String::new(),
            parser: vte::Parser::new(),
            replies: Vec::new(),
        }
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }
    pub fn rows(&self) -> u16 {
        self.rows
    }
    pub fn cursor(&self) -> (u16, u16) {
        self.screen().cursor
    }
    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    pub fn input_modes(&self) -> TerminalInputModes {
        TerminalInputModes {
            application_cursor_keys: self.app_cursor_keys,
            bracketed_paste: self.bracketed_paste,
            mouse_tracking: self.mouse_tracking as i32,
            mouse_encoding: self.mouse_encoding as i32,
        }
    }

    fn screen(&self) -> &Screen {
        self.alt.as_ref().unwrap_or(&self.main)
    }
    fn screen_mut(&mut self) -> &mut Screen {
        self.alt.as_mut().unwrap_or(&mut self.main)
    }

    /// Feeds host output; returns bytes the host expects back, if any.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut parser = std::mem::take(&mut self.parser);
        parser.advance(self, bytes);
        self.parser = parser;
        std::mem::take(&mut self.replies)
    }

    /// The text of one row, trailing blanks trimmed.
    pub fn row_text(&self, row: u16) -> String {
        wire_line(row as u32, &self.screen().rows[row as usize]).text
    }

    /// The cursor as a frame carries it: (character position, row).
    fn wire_cursor(&self) -> (u32, u32) {
        let (x, y) = self.screen().cursor;
        let row = &self.screen().rows[y as usize];
        (char_position(row, x as usize), y as u32)
    }

    /// The rows changed since the last frame (or every row), as a frame.
    pub fn frame(&mut self, session: &str) -> Option<TerminalFrame> {
        let full = self.all_dirty;
        let changed: Vec<u16> = (0..self.rows)
            .filter(|r| full || self.dirty[*r as usize])
            .collect();
        if changed.is_empty()
            && !self.input_modes_dirty
            && self.published_cursor == self.screen().cursor
            && self.published_cursor_visible == self.cursor_visible
        {
            return None;
        }
        self.rev += 1;
        let lines = changed
            .iter()
            .map(|&r| wire_line(r as u32, &self.screen().rows[r as usize]))
            .collect();
        self.dirty.fill(false);
        self.all_dirty = false;
        self.published_cursor = self.screen().cursor;
        self.published_cursor_visible = self.cursor_visible;
        self.input_modes_dirty = false;
        let (cx, cy) = self.wire_cursor();
        Some(TerminalFrame {
            session: session.to_string(),
            rev: self.rev,
            full,
            cols: self.cols as u32,
            rows: self.rows as u32,
            lines,
            cursor_x: cx,
            cursor_y: cy,
            ended: false,
            cursor_hidden: !self.cursor_visible,
            input_modes: Some(self.input_modes()),
            ..Default::default()
        })
    }

    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// A subscriber snapshot must not consume changes pending for other viewers.
    pub fn snapshot(&self, session: &str) -> TerminalFrame {
        let (cx, cy) = self.wire_cursor();
        TerminalFrame {
            session: session.into(),
            rev: self.rev,
            full: true,
            cols: self.cols as u32,
            rows: self.rows as u32,
            cursor_x: cx,
            cursor_y: cy,
            lines: (0..self.rows)
                .map(|r| wire_line(r as u32, &self.screen().rows[r as usize]))
                .collect(),
            cursor_hidden: !self.cursor_visible,
            input_modes: Some(self.input_modes()),
            ..Default::default()
        }
    }

    /// Everything, regardless of what changed.
    pub fn full_frame(&mut self, session: &str) -> TerminalFrame {
        self.all_dirty = true;
        self.frame(session).expect("full frame")
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.main.resize(cols, rows, Some(&mut self.scrollback));
        if let Some(alt) = &mut self.alt {
            alt.resize(cols, rows, None);
        }
        while self.scrollback.len() > self.scrollback_limit {
            self.scrollback.pop_front();
        }
        self.cols = cols;
        self.rows = rows;
        self.dirty = vec![true; rows as usize];
        self.all_dirty = true;
        self.pending_wrap = false;
    }

    /// The last `last` lines of scrollback and screen, oldest first, as the
    /// wire carries them (indexed from 0).
    pub fn history(&self, last: usize) -> Vec<TerminalLine> {
        let screen = self.screen().rows.iter();
        let all = self.scrollback.iter().chain(screen);
        let skip = (self.scrollback.len() + self.rows as usize).saturating_sub(last);
        all.skip(skip)
            .enumerate()
            .map(|(i, cells)| wire_line(i as u32, cells))
            .collect()
    }

    // ------------------------------------------------------------ editing

    fn mark(&mut self, row: u16) {
        if let Some(d) = self.dirty.get_mut(row as usize) {
            *d = true;
        }
    }

    fn mark_all(&mut self) {
        self.all_dirty = true;
    }

    fn scroll_up(&mut self, n: u16) {
        let alt = self.alt.is_some();
        let width = self.cols as usize;
        let mut scrolled_off = Vec::new();
        {
            let screen = self.screen_mut();
            let (top, bottom) = (screen.scroll_top as usize, screen.scroll_bottom as usize);
            for _ in 0..n {
                if top >= screen.rows.len() || bottom >= screen.rows.len() || top > bottom {
                    break;
                }
                let row = screen.rows.remove(top);
                if top == 0 && !alt {
                    scrolled_off.push(row);
                }
                screen.rows.insert(bottom, vec![Cell::default(); width]);
            }
        }
        self.scrollback.extend(scrolled_off);
        while self.scrollback.len() > self.scrollback_limit {
            self.scrollback.pop_front();
        }
        self.mark_all();
    }

    fn scroll_down(&mut self, n: u16) {
        let width = self.cols as usize;
        let screen = self.screen_mut();
        let (top, bottom) = (screen.scroll_top as usize, screen.scroll_bottom as usize);
        for _ in 0..n {
            if top >= screen.rows.len() || bottom >= screen.rows.len() || top > bottom {
                break;
            }
            screen.rows.remove(bottom);
            screen.rows.insert(top, vec![Cell::default(); width]);
        }
        self.mark_all();
    }

    fn linefeed(&mut self) {
        let bottom = self.screen().scroll_bottom;
        let y = self.screen().cursor.1;
        if y == bottom {
            self.scroll_up(1);
        } else if y + 1 < self.rows {
            self.screen_mut().cursor.1 = y + 1;
        }
        self.pending_wrap = false;
    }

    fn put(&mut self, ch: char) {
        // A combining mark, joiner or variation selector takes no cell in the
        // program's layout either: it goes with the character just printed.
        if is_zero_width(ch) {
            self.attach_mark(ch);
            return;
        }
        if self.pending_wrap && self.autowrap {
            self.screen_mut().cursor.0 = 0;
            self.linefeed();
        }
        let mut ch = ch;
        let mut wide = is_wide(ch) && self.cols > 1;
        if wide && self.screen().cursor.0 + 1 >= self.cols {
            if self.autowrap {
                // A wide character does not split across rows.
                self.screen_mut().cursor.0 = 0;
                self.linefeed();
            } else {
                // Without autowrap it cannot fit in the last column.
                (ch, wide) = (' ', false);
            }
        }
        let pen = self.pen;
        let cols = self.cols;
        let (x, y) = self.screen().cursor;
        let screen = self.screen_mut();
        if let Some(row) = screen.rows.get_mut(y as usize) {
            let x = x as usize;
            // Overwriting half of a wide character blanks its other half.
            let end = (x + 1 + usize::from(wide)).min(row.len());
            split_wide_edges(row, x, end);
            if let Some(cell) = row.get_mut(x) {
                *cell = Cell::new(ch, pen);
            }
            if wide {
                if let Some(cell) = row.get_mut(x + 1) {
                    *cell = Cell::new(WIDE_SPACER, pen);
                }
            }
        }
        let advance = if wide { 2 } else { 1 };
        if x + advance < cols {
            screen.cursor.0 = x + advance;
            self.pending_wrap = false;
        } else {
            screen.cursor.0 = cols - 1;
            self.pending_wrap = true;
        }
        self.mark(y);
    }

    /// Draw `mark` on the character just printed: the cell under the cursor
    /// while a wrap is pending, else the one before it (the whole of a wide
    /// character). A third mark on one character, or one with nothing
    /// before it, is dropped.
    fn attach_mark(&mut self, mark: char) {
        let (x, y) = self.screen().cursor;
        let x = x as usize;
        let at = if self.pending_wrap {
            Some(x)
        } else {
            x.checked_sub(1)
        };
        let Some(mut at) = at else { return };
        let Some(row) = self.screen_mut().rows.get_mut(y as usize) else {
            return;
        };
        if at < row.len() && is_right_half(row, at) {
            at -= 1;
        }
        let Some(cell) = row.get_mut(at).filter(|c| c.ch != WIDE_SPACER) else {
            return;
        };
        if let Some(slot) = cell.marks.iter_mut().find(|m| **m == '\0') {
            *slot = mark;
            self.mark(y);
        }
    }

    fn move_to(&mut self, x: i32, y: i32) {
        let (min_y, max_y) = if self.origin_mode {
            (
                self.screen().scroll_top as i32,
                self.screen().scroll_bottom as i32,
            )
        } else {
            (0, self.rows as i32 - 1)
        };
        let x = x.clamp(0, self.cols as i32 - 1) as u16;
        let y = y.clamp(min_y, max_y) as u16;
        self.screen_mut().cursor = (x, y);
        self.pending_wrap = false;
    }

    fn erase_in_line(&mut self, mode: u16) {
        let (x, y) = self.screen().cursor;
        let cols = self.cols as usize;
        let range = match mode {
            0 => x as usize..cols,
            1 => 0..(x as usize + 1).min(cols),
            _ => 0..cols,
        };
        let blank = Cell::new(
            ' ',
            Style {
                bg: self.pen.bg,
                ..Style::default()
            },
        );
        if let Some(row) = self.screen_mut().rows.get_mut(y as usize) {
            split_wide_edges(row, range.start, range.end);
            for cell in &mut row[range] {
                *cell = blank;
            }
        }
        self.mark(y);
    }

    fn erase_in_display(&mut self, mode: u16) {
        let (_, y) = self.screen().cursor;
        let rows = self.rows;
        match mode {
            0 => {
                self.erase_in_line(0);
                for r in y + 1..rows {
                    self.clear_row(r);
                }
            }
            1 => {
                for r in 0..y {
                    self.clear_row(r);
                }
                self.erase_in_line(1);
            }
            _ => {
                for r in 0..rows {
                    self.clear_row(r);
                }
                if mode == 3 {
                    self.scrollback.clear();
                }
            }
        }
    }

    fn clear_row(&mut self, r: u16) {
        let bg = self.pen.bg;
        if let Some(row) = self.screen_mut().rows.get_mut(r as usize) {
            for cell in row.iter_mut() {
                *cell = Cell::new(
                    ' ',
                    Style {
                        bg,
                        ..Style::default()
                    },
                );
            }
        }
        self.mark(r);
    }

    fn sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.pen = Style::default();
            return;
        }
        let flat: Vec<u16> = params.iter().flat_map(|p| p.iter().copied()).collect();
        let mut i = 0;
        while i < flat.len() {
            let p = flat[i];
            match p {
                0 => self.pen = Style::default(),
                1 => self.pen.flags |= FLAG_BOLD,
                2 => self.pen.flags |= FLAG_DIM,
                3 => self.pen.flags |= FLAG_ITALIC,
                4 => self.pen.flags |= FLAG_UNDERLINE,
                7 => self.pen.flags |= FLAG_INVERSE,
                9 => self.pen.flags |= FLAG_STRIKE,
                22 => self.pen.flags &= !(FLAG_BOLD | FLAG_DIM),
                23 => self.pen.flags &= !FLAG_ITALIC,
                24 => self.pen.flags &= !FLAG_UNDERLINE,
                27 => self.pen.flags &= !FLAG_INVERSE,
                29 => self.pen.flags &= !FLAG_STRIKE,
                30..=37 => self.pen.fg = 0x0200_0000 | (p - 30) as u32,
                38 | 48 => {
                    let (color, used) = extended_color(&flat[i + 1..]);
                    if p == 38 {
                        self.pen.fg = color;
                    } else {
                        self.pen.bg = color;
                    }
                    i += used;
                }
                39 => self.pen.fg = 0,
                40..=47 => self.pen.bg = 0x0200_0000 | (p - 40) as u32,
                49 => self.pen.bg = 0,
                90..=97 => self.pen.fg = 0x0200_0000 | (p - 90 + 8) as u32,
                100..=107 => self.pen.bg = 0x0200_0000 | (p - 100 + 8) as u32,
                _ => {}
            }
            i += 1;
        }
    }

    fn set_private_mode(&mut self, mode: u16, on: bool) {
        match mode {
            1 => {
                self.input_modes_dirty |= self.app_cursor_keys != on;
                self.app_cursor_keys = on;
            }
            6 => {
                self.origin_mode = on;
                self.move_to(0, 0);
            }
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            9 | 1000..=1003 => {
                // Highlight tracking (1001) requires an application handshake.
                // Keep input local while that unsupported mode is selected.
                let kind = MouseTracking::try_from(i32::from(mode)).unwrap_or_default();
                if on || self.mouse_tracking == kind {
                    let next = if on { kind } else { MouseTracking::Off };
                    self.input_modes_dirty |= self.mouse_tracking != next;
                    self.mouse_tracking = next;
                }
            }
            1005 | 1006 | 1015 | 1016 => {
                let encoding = MouseEncoding::try_from(i32::from(mode)).unwrap_or_default();
                if on || self.mouse_encoding == encoding {
                    let next = if on { encoding } else { MouseEncoding::Classic };
                    self.input_modes_dirty |= self.mouse_encoding != next;
                    self.mouse_encoding = next;
                }
            }
            2004 => {
                self.input_modes_dirty |= self.bracketed_paste != on;
                self.bracketed_paste = on;
            }
            47 | 1047 | 1049 => {
                if on && self.alt.is_none() {
                    let mut alt = Screen::new(self.cols, self.rows);
                    if mode == 1049 {
                        self.main.saved_cursor = self.main.cursor;
                    }
                    alt.cursor = self.main.cursor;
                    self.alt = Some(alt);
                    self.mark_all();
                } else if !on && self.alt.is_some() {
                    self.alt = None;
                    if mode == 1049 {
                        self.main.cursor = self.main.saved_cursor;
                    }
                    self.mark_all();
                }
            }
            _ => {}
        }
    }
}

fn extended_color(rest: &[u16]) -> (Color, usize) {
    match rest.first() {
        Some(5) => (
            0x0200_0000 | rest.get(1).copied().unwrap_or(0) as u32 & 0xff,
            2,
        ),
        Some(2) => {
            let r = rest.get(1).copied().unwrap_or(0) as u32 & 0xff;
            let g = rest.get(2).copied().unwrap_or(0) as u32 & 0xff;
            let b = rest.get(3).copied().unwrap_or(0) as u32 & 0xff;
            (0x0100_0000 | (r << 16) | (g << 8) | b, 4)
        }
        _ => (0, 0),
    }
}

fn param(params: &Params, index: usize, default: u16) -> u16 {
    params
        .iter()
        .nth(index)
        .and_then(|p| p.first().copied())
        .filter(|v| *v != 0)
        .unwrap_or(default)
}

impl Perform for Grid {
    fn print(&mut self, c: char) {
        self.put(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => self.linefeed(),
            b'\r' => {
                self.screen_mut().cursor.0 = 0;
                self.pending_wrap = false;
            }
            0x08 => {
                let x = self.screen().cursor.0;
                self.screen_mut().cursor.0 = x.saturating_sub(1);
                self.pending_wrap = false;
            }
            b'\t' => {
                let x = self.screen().cursor.0;
                let next = ((x / 8) + 1) * 8;
                self.screen_mut().cursor.0 = next.min(self.cols - 1);
                self.pending_wrap = false;
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        let (x, y) = self.screen().cursor;
        match action {
            'A' => self.move_to(x as i32, y as i32 - param(params, 0, 1) as i32),
            'B' | 'e' => self.move_to(x as i32, y as i32 + param(params, 0, 1) as i32),
            'C' | 'a' => self.move_to(x as i32 + param(params, 0, 1) as i32, y as i32),
            'D' => self.move_to(x as i32 - param(params, 0, 1) as i32, y as i32),
            'E' => self.move_to(0, y as i32 + param(params, 0, 1) as i32),
            'F' => self.move_to(0, y as i32 - param(params, 0, 1) as i32),
            'G' | '`' => self.move_to(param(params, 0, 1) as i32 - 1, y as i32),
            'd' => self.move_to(x as i32, param(params, 0, 1) as i32 - 1),
            'H' | 'f' => {
                let row = param(params, 0, 1) as i32 - 1;
                let col = param(params, 1, 1) as i32 - 1;
                let base = if self.origin_mode {
                    self.screen().scroll_top as i32
                } else {
                    0
                };
                self.move_to(col, base + row);
            }
            'J' => self.erase_in_display(param(params, 0, 0)),
            'K' => self.erase_in_line(param(params, 0, 0)),
            'L' => {
                let n = param(params, 0, 1);
                let bottom = self.screen().scroll_bottom;
                let saved_top = self.screen().scroll_top;
                if y <= bottom {
                    self.screen_mut().scroll_top = y;
                    self.scroll_down(n);
                    self.screen_mut().scroll_top = saved_top;
                }
            }
            'M' => {
                let n = param(params, 0, 1);
                let bottom = self.screen().scroll_bottom;
                let saved_top = self.screen().scroll_top;
                if y <= bottom {
                    self.screen_mut().scroll_top = y;
                    self.scroll_up(n);
                    self.screen_mut().scroll_top = saved_top;
                }
            }
            'P' => {
                let n = param(params, 0, 1) as usize;
                let cols = self.cols as usize;
                if let Some(row) = self.screen_mut().rows.get_mut(y as usize) {
                    let x = x as usize;
                    split_wide_edges(row, x, (x + n).min(cols));
                    for _ in 0..n.min(cols - x) {
                        row.remove(x);
                        row.push(Cell::default());
                    }
                }
                self.mark(y);
            }
            '@' => {
                let n = param(params, 0, 1) as usize;
                let cols = self.cols as usize;
                if let Some(row) = self.screen_mut().rows.get_mut(y as usize) {
                    let x = x as usize;
                    split_wide_edges(row, x, x);
                    for _ in 0..n.min(cols - x) {
                        row.insert(x, Cell::default());
                        row.pop();
                    }
                    // A wide character pushed into the last column lost its
                    // right half.
                    if row
                        .last()
                        .is_some_and(|c| c.ch != WIDE_SPACER && is_wide(c.ch))
                    {
                        row[cols - 1] = Cell::new(' ', row[cols - 1].style);
                    }
                }
                self.mark(y);
            }
            'X' => {
                let n = param(params, 0, 1) as usize;
                let cols = self.cols as usize;
                if let Some(row) = self.screen_mut().rows.get_mut(y as usize) {
                    split_wide_edges(row, x as usize, (x as usize + n).min(cols));
                    for cell in &mut row[x as usize..(x as usize + n).min(cols)] {
                        *cell = Cell::default();
                    }
                }
                self.mark(y);
            }
            'S' => self.scroll_up(param(params, 0, 1)),
            'T' => self.scroll_down(param(params, 0, 1)),
            'm' => self.sgr(params),
            'r' => {
                let top = param(params, 0, 1).saturating_sub(1);
                let bottom = param(params, 1, self.rows)
                    .saturating_sub(1)
                    .min(self.rows - 1);
                if top < bottom {
                    let screen = self.screen_mut();
                    screen.scroll_top = top;
                    screen.scroll_bottom = bottom;
                }
                self.move_to(0, 0);
            }
            'h' | 'l' if !ignore && intermediates == b"?" => {
                let on = action == 'h';
                for p in params.iter() {
                    if let [mode] = p {
                        self.set_private_mode(*mode, on);
                    }
                }
            }
            's' => self.screen_mut().saved_cursor = (x, y),
            'u' => {
                let saved = self.screen().saved_cursor;
                self.move_to(saved.0 as i32, saved.1 as i32);
            }
            'n' => {
                if param(params, 0, 0) == 6 {
                    self.replies
                        .extend_from_slice(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
                }
            }
            // Only queries with a single zero/default parameter request a reply.
            // Answering DA2/DA3 with DA1 leaks replies into tmux's shell input.
            'c' if !ignore
                && params.iter().count() == 1
                && params.iter().next() == Some(&[0][..]) =>
            {
                match intermediates {
                    [] => self.replies.extend_from_slice(b"\x1b[?62;22c"),
                    [b'>'] => self.replies.extend_from_slice(b"\x1b[>1;0;0c"),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        match byte {
            b'7' => self.screen_mut().saved_cursor = self.screen().cursor,
            b'8' => {
                let saved = self.screen().saved_cursor;
                self.move_to(saved.0 as i32, saved.1 as i32);
            }
            b'D' => self.linefeed(),
            b'E' => {
                self.screen_mut().cursor.0 = 0;
                self.linefeed();
            }
            b'M' => {
                let top = self.screen().scroll_top;
                let y = self.screen().cursor.1;
                if y == top {
                    self.scroll_down(1);
                } else {
                    self.screen_mut().cursor.1 = y - 1;
                }
            }
            b'c' if !ignore && intermediates.is_empty() => {
                // RIS resets terminal state, never the subscription sequence.
                let (cols, rows, rev) = (self.cols, self.rows, self.rev);
                *self = Grid::new(cols, rows);
                self.rev = rev;
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if let (Some(kind), Some(text)) = (params.first(), params.get(1))
            && matches!(*kind, b"0" | b"2")
        {
            self.title = String::from_utf8_lossy(text).into_owned();
        }
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}
    fn put(&mut self, _byte: u8) {}
    fn unhook(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(grid: &Grid) -> Vec<String> {
        (0..grid.rows()).map(|r| grid.row_text(r)).collect()
    }

    #[test]
    fn wide_characters_take_two_cells_and_hide_the_cursor_when_asked() {
        let mut g = Grid::new(6, 2);
        g.feed("中a".as_bytes());
        assert_eq!(
            g.cursor(),
            (3, 0),
            "the wide character advances two columns"
        );
        assert_eq!(g.row_text(0), "中a");
        g.feed(b"\x1b[1;2Hb");
        assert_eq!(
            g.row_text(0),
            " ba",
            "overwriting half of it blanks the other half"
        );
        g.feed("\x1b[2;6H字".as_bytes());
        assert_eq!(
            (g.row_text(1).as_str(), g.cursor()),
            ("字", (2, 1)),
            "a wide character in the last column wraps whole to a new row"
        );
        g.feed(b"\x1b[?25l");
        let frame = g.frame("s").unwrap();
        assert!(frame.cursor_hidden);
        g.feed(b"\x1b[?25h");
        assert!(
            !g.frame("s").unwrap().cursor_hidden,
            "showing the cursor alone is a frame"
        );
    }

    #[test]
    fn wide_characters_reach_the_wire_one_unit_per_character() {
        let mut g = Grid::new(8, 1);
        g.feed("\x1b[31m中\x1b[0ma".as_bytes());
        let frame = g.frame("s").unwrap();
        let line = &frame.lines[0];
        assert_eq!(line.text, "中a");
        assert_eq!(line.cell_widths, vec![2, 1]);
        let runs = decode_styles(&line.styles);
        assert_eq!(runs[0].len, 1, "the wide character is one style unit");
        assert_eq!(runs[0].style.fg, 0x0200_0001);
        assert_eq!(
            runs.iter().map(|r| r.len as usize).sum::<usize>(),
            7,
            "two characters, then the five blank cells"
        );
        assert_eq!(
            (frame.cursor_x, frame.cursor_y),
            (2, 0),
            "the cursor counts characters"
        );
        assert_eq!(frame.cols, 8, "cols counts cells");

        g.feed("e\u{301}\u{FE0F}x".as_bytes());
        assert_eq!(g.row_text(0), "中ae\u{301}\u{FE0F}x", "marks take no cell");
        assert_eq!(g.cursor(), (5, 0));
        let frame = g.frame("s").unwrap();
        assert_eq!(frame.lines[0].cell_widths, vec![2, 1, 1, 0, 0, 1]);
        assert_eq!(
            frame.cursor_x, 6,
            "the marks are characters before the cursor"
        );
        assert_eq!(
            decode_styles(&frame.lines[0].styles)
                .iter()
                .map(|r| r.len as usize)
                .sum::<usize>(),
            9
        );

        let narrow = Grid::new(4, 1).snapshot("s");
        assert!(
            narrow.lines[0].cell_widths.is_empty(),
            "a row of narrow cells sends no widths"
        );
    }

    #[test]
    fn widths_follow_the_programs_where_the_table_differs() {
        assert_eq!(char_cells('\u{AD}'), 1, "soft hyphen");
        assert_eq!(char_cells('\u{3164}'), 2, "Hangul filler");
        assert_eq!(char_cells('\u{FFA0}'), 1, "halfwidth Hangul filler");
        assert_eq!(char_cells('\u{1F44D}'), 2);
        // A skin tone takes its own two cells, as the shell's wcwidth gives
        // it; only a terminal that clusters emoji draws it on the one before.
        let mut g = Grid::new(8, 1);
        g.feed("\u{1F44D}\u{1F3FB}x".as_bytes());
        assert_eq!(g.cursor(), (5, 0));
        assert_eq!(g.frame("s").unwrap().lines[0].cell_widths, vec![2, 2, 1]);
        // A soft hyphen keeps its cell, as `ls` pads for it.
        let mut g = Grid::new(8, 1);
        g.feed("a\u{AD}b".as_bytes());
        assert_eq!(g.cursor(), (3, 0));
    }

    #[test]
    fn a_cursor_on_the_right_half_is_on_the_wide_character() {
        let mut g = Grid::new(4, 1);
        g.feed("ab中".as_bytes());
        assert_eq!(g.cursor(), (3, 0), "a wrap is pending on the right half");
        assert_eq!(g.frame("s").unwrap().cursor_x, 2);
        let mut g = Grid::new(8, 1);
        g.feed("中a\x1b[1;2H".as_bytes());
        assert_eq!(g.frame("s").unwrap().cursor_x, 0);
    }

    #[test]
    fn marks_stay_on_their_character() {
        // Decomposed Hangul: a wide initial with two marks, then a narrow letter.
        let mut g = Grid::new(8, 1);
        g.feed("\u{1112}\u{1161}\u{11AB}x".as_bytes());
        assert_eq!(g.cursor(), (3, 0));
        let line = &g.frame("s").unwrap().lines[0];
        assert_eq!(line.text, "\u{1112}\u{1161}\u{11AB}x");
        assert_eq!(line.cell_widths, vec![2, 0, 0, 1]);
        // Thai: a consonant with a vowel and a tone mark above it.
        let mut g = Grid::new(8, 1);
        g.feed("\u{0E01}\u{0E35}\u{0E48}!".as_bytes());
        assert_eq!(g.row_text(0), "\u{0E01}\u{0E35}\u{0E48}!");
        assert_eq!(g.cursor(), (2, 0));
        // A third mark, or one with nothing before it, is dropped.
        let mut g = Grid::new(8, 1);
        g.feed("\u{301}e\u{301}\u{302}\u{303}".as_bytes());
        assert_eq!(g.row_text(0), "e\u{301}\u{302}");
        // A mark printed while a wrap is pending goes on the last character.
        let mut g = Grid::new(2, 2);
        g.feed("a\u{3042}\u{3099}".as_bytes());
        assert_eq!(g.row_text(0), "a");
        assert_eq!(g.row_text(1), "\u{3042}\u{3099}");
        let mut g = Grid::new(2, 1);
        g.feed("ab\u{301}".as_bytes());
        assert_eq!(g.row_text(0), "ab\u{301}");
        // Overwriting the character drops its marks.
        g.feed(b"\x1b[1;2Hc");
        assert_eq!(g.row_text(0), "ac");
    }

    #[test]
    fn a_wide_character_never_keeps_half_a_cell() {
        let mut g = Grid::new(4, 1);
        g.feed("ab中".as_bytes());
        g.resize(3, 1);
        let line = &g.snapshot("s").lines[0];
        assert_eq!(
            (line.text.as_str(), line.cell_widths.is_empty()),
            ("ab", true)
        );
        let mut g = Grid::new(4, 1);
        g.feed("\x1b[?7labc中".as_bytes());
        assert_eq!(g.row_text(0), "abc", "without autowrap it does not fit");
        assert!(g.snapshot("s").lines[0].cell_widths.is_empty());
    }

    #[test]
    fn edits_that_cut_a_wide_character_blank_both_halves() {
        let cases: [(&[u8], &str); 5] = [
            (b"\x1b[1;2H\x1b[P", " ab"),
            (b"\x1b[1;2H\x1b[@", "   ab"),
            (b"\x1b[1;1H\x1b[X", "  ab"),
            (b"\x1b[1;2H\x1b[K", ""),
            (b"\x1b[1;2H\x1b[1K", "  ab"),
        ];
        for (edit, row) in cases {
            let mut g = Grid::new(6, 1);
            g.feed("中ab".as_bytes());
            g.feed(edit);
            assert_eq!(g.row_text(0), row, "{:?}", String::from_utf8_lossy(edit));
            let line = &g.snapshot("s").lines[0];
            assert!(!line.text.contains('\0'));
            assert!(
                line.cell_widths.is_empty(),
                "no half of the wide character is left"
            );
        }
        let mut g = Grid::new(4, 1);
        g.feed("ab中\x1b[1;1H\x1b[@".as_bytes());
        assert_eq!(
            g.row_text(0),
            " ab",
            "a wide character pushed to the last column is blanked"
        );
    }

    #[test]
    fn history_carries_scrollback_and_screen_as_wire_lines() {
        let mut g = Grid::new(6, 2);
        g.feed("one\r\n中\r\nthree".as_bytes());
        let lines = g.history(10);
        let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(text, ["one", "中", "three"]);
        assert_eq!(lines.iter().map(|l| l.index).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(lines[1].cell_widths, vec![2]);
        assert_eq!(g.history(2).len(), 2);
    }

    #[test]
    fn shrink_then_repaint_preserves_each_real_output_line_once() {
        let mut g = Grid::new(12, 6);
        let output = b"same\r\nsame\r\n> ";
        g.feed(output);
        for _ in 0..2 {
            g.resize(8, 3);
            // ConPTY repaints from the top, even when no line scrolled off.
            g.feed(b"\x1b[H\x1b[2J");
            g.feed(output);
            let history = g.history(20);
            let lines: Vec<_> = history.iter().map(|line| line.text.as_str()).collect();
            assert_eq!(lines, ["same", "same", ">"]);
            assert_eq!(g.cursor(), (2, 2));
            g.resize(12, 6);
        }
    }

    #[test]
    fn shrink_scrolls_only_the_overflow_and_keeps_original_cells() {
        let mut g = Grid::new(8, 6);
        g.feed("first中\r\ntwo\r\nthree\r\n> ".as_bytes());
        g.resize(5, 3);
        assert_eq!(g.cursor(), (2, 2));
        assert_eq!(text(&g), ["two", "three", ">"]);
        let history = g.history(10);
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].text, "first中");
        assert_eq!(history[0].cell_widths, [1, 1, 1, 1, 1, 2]);
    }

    #[test]
    fn shrink_does_not_add_alternate_screen_rows_to_shell_history() {
        let mut g = Grid::new(8, 4);
        g.feed(b"one\r\ntwo\r\nthree\r\n> ");
        g.feed(b"\x1b[?1049h\x1b[Halt\r\napp\r\nend");
        g.resize(6, 2);
        g.feed(b"\x1b[?1049l");
        assert_eq!(g.cursor(), (2, 1));
        let history = g.history(10);
        let lines: Vec<_> = history.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(lines, ["one", "two", "three", ">"]);
    }

    #[test]
    fn subscriber_snapshot_preserves_pending_rows_and_cursor_only_updates() {
        let mut grid = Grid::new(20, 4);
        let initial = grid.full_frame("s");
        grid.feed(b"hello");
        let snapshot = grid.snapshot("s");
        assert_eq!(snapshot.rev, initial.rev);
        assert_eq!(snapshot.lines[0].text, "hello");
        let delta = grid.frame("s").unwrap();
        assert_eq!(delta.rev, initial.rev + 1);
        assert_eq!(delta.lines[0].text, "hello");
        grid.feed(b"\x1b[3;8H");
        let cursor = grid.frame("s").unwrap();
        assert_eq!((cursor.cursor_x, cursor.cursor_y), (7, 2));
        assert!(cursor.lines.is_empty());
        assert!(grid.frame("s").is_none());
    }

    #[test]
    fn prints_wraps_and_scrolls() {
        let mut g = Grid::new(5, 2);
        g.feed(b"hello worl");
        assert_eq!(text(&g), vec!["hello", " worl"]);
        assert_eq!(g.cursor(), (4, 1));
        g.feed(b"d\r\nnext");
        assert_eq!(text(&g), vec!["d", "next"]);
        let history: Vec<String> = g.history(10).into_iter().map(|l| l.text).collect();
        assert_eq!(history, vec!["hello", " worl", "d", "next"]);
    }

    #[test]
    fn frames_report_changed_rows_only() {
        let mut g = Grid::new(10, 3);
        let first = g.frame("s").unwrap();
        assert!(first.full);
        assert_eq!(first.lines.len(), 3);
        assert!(g.frame("s").is_none());
        g.feed(b"\x1b[2;1Hrow two");
        let delta = g.frame("s").unwrap();
        assert!(!delta.full);
        assert_eq!(delta.lines.len(), 1);
        assert_eq!(delta.lines[0].index, 1);
        assert_eq!(delta.lines[0].text, "row two");
        assert_eq!((delta.cursor_x, delta.cursor_y), (7, 1));
    }

    #[test]
    fn styles_round_trip_and_erase() {
        let mut g = Grid::new(8, 1);
        g.feed(b"\x1b[1;31mab\x1b[0mcd");
        let frame = g.frame("s").unwrap();
        let runs = decode_styles(&frame.lines[0].styles);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].len, 2);
        assert_eq!(runs[0].style.fg, 0x0200_0001);
        assert_eq!(runs[0].style.flags & FLAG_BOLD, FLAG_BOLD);
        assert_eq!(runs[1].len, 6);
        assert_eq!(runs[1].style, Style::default());
        g.feed(b"\x1b[38;2;10;20;30mZ");
        assert_eq!(g.screen().rows[0][4].style.fg, 0x010a141e);
        g.feed(b"\x1b[2K");
        assert_eq!(g.row_text(0), "");
        assert!(encode_styles(&g.screen().rows[0]).is_empty());
    }

    #[test]
    fn alt_screen_and_resize() {
        let mut g = Grid::new(6, 2);
        g.feed(b"main");
        g.feed(b"\x1b[?1049h\x1b[Halt");
        assert_eq!(text(&g), vec!["alt", ""]);
        g.feed(b"\x1b[?1049l");
        assert_eq!(text(&g), vec!["main", ""]);
        assert_eq!(g.cursor(), (4, 0));
        g.resize(3, 3);
        assert_eq!(g.cols(), 3);
        assert_eq!(text(&g), vec!["mai", "", ""]);
        assert!(g.frame("s").unwrap().full);
        g.feed(b"\x1b[6n");
        assert_eq!(g.feed(b""), b"");
    }

    #[test]
    fn device_attributes_reply_only_to_supported_queries() {
        let mut g = Grid::new(80, 24);
        for query in [b"\x1b[c".as_slice(), b"\x1b[0c"] {
            assert_eq!(g.feed(query), b"\x1b[?62;22c");
        }
        for query in [b"\x1b[>c".as_slice(), b"\x1b[>0c"] {
            assert_eq!(g.feed(query), b"\x1b[>1;0;0c");
        }
        for sequence in [
            b"\x1b[?62;22c".as_slice(),
            b"\x1b[>1;0;0c",
            b"\x1b[=c",
            b"\x1b[1c",
            b"\x1b[0;0c",
            b"\x1b[0:0c",
            b"\x1b[?0c",
        ] {
            assert!(g.feed(sequence).is_empty());
        }
    }

    #[test]
    fn vt_input_modes_publish_without_rows_and_survive_subscription_resync() {
        let mut grid = Grid::new(80, 4);
        let full = grid.full_frame("pty");
        assert_eq!(full.input_modes, Some(Default::default()));
        grid.feed(b"\x1b[?1;20");
        assert!(grid.frame("pty").is_none());
        grid.feed(b"04h");
        let modes = TerminalInputModes {
            application_cursor_keys: true,
            bracketed_paste: true,
            ..Default::default()
        };
        assert_eq!(grid.snapshot("pty").input_modes, Some(modes));
        let delta = grid.frame("pty").unwrap();
        assert!(!delta.full && delta.lines.is_empty() && delta.rev > full.rev);
        assert_eq!(delta.input_modes, Some(modes));
        grid.feed(b"\x1b[?1;2004h\x1b[1;2004l\x1b[?1:2l");
        assert!(grid.frame("pty").is_none());
        grid.feed(b"X");
        assert_eq!(grid.frame("pty").unwrap().input_modes, Some(modes));
        grid.feed(b"\x1b[?1l");
        let normal = grid.frame("pty").unwrap();
        assert_eq!(
            normal.input_modes,
            Some(TerminalInputModes {
                bracketed_paste: true,
                ..Default::default()
            })
        );
        grid.feed(b"\x1bc");
        let reset = grid.frame("pty").unwrap();
        assert!(reset.full && reset.rev > normal.rev);
        assert_eq!(reset.input_modes, Some(Default::default()));
        assert!(grid.frame("pty").is_none());
    }

    #[test]
    fn cursor_report_is_a_reply() {
        let mut g = Grid::new(10, 2);
        g.feed(b"\x1b[2;3H");
        let reply = g.feed(b"\x1b[6n");
        assert_eq!(reply, b"\x1b[2;3R");
        assert!(!g.bracketed_paste);
        g.feed(b"\x1b[?2004h");
        assert!(g.bracketed_paste);
    }
}
