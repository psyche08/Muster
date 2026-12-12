//! A Windows Terminal tab owns its dimensions and lifetime. Only an attached
//! viewer polls its console, and unchanged rows stay off the network.
use crate::{Error, TerminalFrame, TerminalLine, TerminalSession, grid};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

pub trait Host: Send + Sync + std::fmt::Debug {
    fn can_launch(&self) -> bool;
    fn sessions(&self) -> BoxFuture<'_, Result<Vec<TerminalSession>, Error>>;
    fn create(&self) -> BoxFuture<'_, Result<TerminalSession, Error>>;
    fn screen<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<TerminalFrame, Error>>;
    fn input<'a>(&'a self, id: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), Error>>;
}

pub struct Service(pub(crate) Arc<dyn Host>);

impl Service {
    pub async fn watch_sessions(
        &self,
        out: mpsc::Sender<Vec<TerminalSession>>,
    ) -> Result<(), Error> {
        let mut last = None;
        loop {
            let sessions = self.0.sessions().await?;
            if last.as_ref() != Some(&sessions) {
                if out.send(sessions.clone()).await.is_err() {
                    return Ok(());
                }
                last = Some(sessions);
            }
            tokio::select! {
                _ = out.closed() => return Ok(()),
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    }

    pub async fn attach(
        &self,
        id: &str,
        mut rev: u64,
        out: mpsc::Sender<TerminalFrame>,
    ) -> Result<(), Error> {
        let mut previous = None;
        loop {
            let next = self.0.screen(id).await?;
            let ended = next.ended;
            if let Some(mut frame) = delta(previous.as_ref(), &next) {
                rev = rev.saturating_add(1);
                frame.rev = rev;
                if out.send(frame).await.is_err() || ended {
                    return Ok(());
                }
                previous = Some(next);
            }
            tokio::select! {
                _ = out.closed() => return Ok(()),
                _ = tokio::time::sleep(Duration::from_millis(80)) => {}
            }
        }
    }

    pub async fn history(&self, id: &str, count: u32) -> Result<Vec<TerminalLine>, Error> {
        let frame = self.0.screen(id).await?;
        if frame.ended {
            return Err(Error::NotFound("Windows Terminal tab closed".into()));
        }
        let start = frame.lines.len().saturating_sub(count.max(1) as usize);
        Ok(frame.lines.into_iter().skip(start).collect())
    }
}

fn delta(previous: Option<&TerminalFrame>, next: &TerminalFrame) -> Option<TerminalFrame> {
    if previous == Some(next) {
        return None;
    }
    let mut frame = next.clone();
    if let Some(old) = previous
        && !next.ended
        && (old.cols, old.rows) == (next.cols, next.rows)
    {
        frame.full = false;
        frame
            .lines
            .retain(|row| old.lines.get(row.index as usize) != Some(row));
    }
    Some(frame)
}

/// Convert UTF-16 console cells to the scalar-indexed terminal wire format.
/// Legacy Win32 colours are BGRI, while the shared palette is RGBI.
pub fn row(index: u32, cells: &[(u16, u16)], cursor: &mut u32) -> TerminalLine {
    let palette = |c: u16| 0x02000000 | u32::from((c & 10) | ((c & 1) << 2) | ((c & 4) >> 2));
    let mut units = Vec::new();
    let mut widths = Vec::new();
    let mut i = 0;
    let x = *cursor as usize;
    while i < cells.len() {
        let (unit, attr) = cells[i];
        let pair = (0xd800..=0xdbff).contains(&unit)
            && cells
                .get(i + 1)
                .is_some_and(|c| (0xdc00..=0xdfff).contains(&c.0));
        let wide =
            pair || (attr & 0x100 != 0 && cells.get(i + 1).is_some_and(|c| c.1 & 0x200 != 0));
        let ch = if pair {
            char::decode_utf16([unit, cells[i + 1].0])
                .next()
                .unwrap()
                .unwrap_or(char::REPLACEMENT_CHARACTER)
        } else {
            char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER)
        };
        if x == i || (wide && x == i + 1) {
            *cursor = units.len() as u32;
        }
        let style = grid::Style {
            fg: palette(attr),
            bg: palette(attr >> 4),
            flags: if attr & 0x4000 != 0 {
                grid::FLAG_INVERSE
            } else {
                0
            } | if attr & 0x8000 != 0 {
                grid::FLAG_UNDERLINE
            } else {
                0
            },
        };
        units.push(grid::Cell::new(
            if ch.is_control() { ' ' } else { ch },
            style,
        ));
        widths.push(if wide { 2 } else { 1 });
        i += if wide { 2 } else { 1 };
    }
    let len = units.iter().rposition(|c| c.ch != ' ').map_or(0, |v| v + 1);
    widths.truncate(len);
    if widths.iter().all(|w| *w == 1) {
        widths.clear();
    }
    TerminalLine {
        index,
        text: units[..len].iter().map(|c| c.ch).collect(),
        styles: grid::encode_styles(&units),
        cell_widths: widths,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_cells_and_deltas_follow_the_terminal_wire() {
        let mut cursor = 4;
        let line = row(
            0,
            &[
                ('中' as u16, 0x104),
                ('中' as u16, 0x204),
                (0xd83d, 7),
                (0xde42, 7),
                (32, 7),
            ],
            &mut cursor,
        );
        assert_eq!(line.text, "中🙂");
        assert_eq!(line.cell_widths, [2, 2]);
        assert_eq!(cursor, 2);
        assert_eq!(grid::decode_styles(&line.styles)[0].style.fg, 0x02000001);
        let old = TerminalFrame {
            full: true,
            cols: 5,
            rows: 1,
            lines: vec![line],
            ..Default::default()
        };
        assert!(delta(Some(&old), &old).is_none());
        let mut next = old.clone();
        next.cursor_x = 2;
        assert!(delta(Some(&old), &next).unwrap().lines.is_empty());
        next.lines[0].styles.clear();
        assert_eq!(delta(Some(&old), &next).unwrap().lines.len(), 1);
        next.cols += 1;
        assert!(delta(Some(&old), &next).unwrap().full);
    }
}
