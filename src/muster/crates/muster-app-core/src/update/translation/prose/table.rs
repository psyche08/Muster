//! Recognize a pipe table only with a matching Markdown delimiter row.
//! Offsets let the translator replace just prose, retaining the source layout.
use super::Protected;
use std::ops::Range;

type Cells = Vec<Range<usize>>;
pub(super) enum Kind {
    Ordinary,
    Header(Cells),
    Divider,
    Body(Cells),
}
pub(super) struct Row<'a> {
    pub raw: &'a str,
    pub skip: bool,
    pub kind: Kind,
}

pub(super) fn cells(line: &str) -> Cells {
    if !line.contains('|') {
        return vec![];
    }
    let mut parts = vec![];
    let mut start = 0;
    let mut bytes = line.bytes().enumerate().peekable();
    let mut ticks = 0;
    while let Some((i, b)) = bytes.next() {
        match b {
            b'\\' => {
                bytes.next();
            }
            b'`' => {
                let mut n = 1;
                while bytes.next_if(|(_, b)| *b == b'`').is_some() {
                    n += 1;
                }
                if ticks == 0 {
                    ticks = n;
                } else if ticks == n {
                    ticks = 0;
                }
            }
            b'|' if ticks == 0 => {
                if start > 0 || !line[..i].trim().is_empty() {
                    parts.push(start..i);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start == 0 {
        return vec![];
    }
    if !line[start..].trim().is_empty() {
        parts.push(start..line.len());
    }
    for part in &mut parts {
        let s = &line[part.clone()];
        part.start += s.len() - s.trim_start().len();
        part.end = part.start + s.trim().len();
    }
    parts
}

pub(super) fn rows(text: &str, tables: bool) -> impl Iterator<Item = Row<'_>> {
    let mut raw = text.split_inclusive('\n').peekable();
    let mut protected = Protected::default();
    let mut columns = 0;
    let mut divider = false;
    std::iter::from_fn(move || {
        let line = raw.next()?;
        let skip = protected.skip(line);
        let mut row = Row {
            raw: line,
            skip: skip || (line.trim().starts_with('|') && line.trim().ends_with('|')),
            kind: Kind::Ordinary,
        };
        if !tables || skip {
            columns = 0;
        } else if std::mem::take(&mut divider) {
            row.kind = Kind::Divider;
            row.skip = true;
        } else {
            let fields = cells(line);
            if columns > 0 && fields.len() == columns {
                row.kind = Kind::Body(fields);
            } else {
                columns = 0;
                if !fields.is_empty()
                    && raw.peek().is_some_and(|next| {
                        let rules = cells(next);
                        rules.len() == fields.len()
                            && rules.iter().all(|c| {
                                let d = next[c.clone()].trim_matches(':');
                                !d.is_empty() && d.bytes().all(|b| b == b'-')
                            })
                    })
                {
                    columns = fields.len();
                    divider = true;
                    row.kind = Kind::Header(fields);
                }
            }
        }
        Some(row)
    })
}
