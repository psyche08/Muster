//! Only prose crosses the translation gateway. Restore literals locally
//! before sending a draft or pairing a reply with its original paragraphs.
use super::{han, is_han};
use muster_proto::app::{MessagePart, message_part::ComparisonRow};

mod table;

fn command(s: &str) -> bool {
    let s = s.trim_start();
    if ["$ ", "% ", "./", "../", "~/", "#!", "PS "]
        .iter()
        .any(|p| s.starts_with(p))
    {
        return true;
    }
    let mut words = s.split_whitespace();
    let first = words.next().unwrap_or_default();
    let second = words.next().unwrap_or_default();
    const COMMANDS: &[&str] = &[
        "git",
        "cargo",
        "rustup",
        "npm",
        "npx",
        "yarn",
        "pnpm",
        "bun",
        "node",
        "python",
        "python3",
        "pip",
        "pip3",
        "uv",
        "brew",
        "cmake",
        "curl",
        "wget",
        "ssh",
        "scp",
        "rsync",
        "docker",
        "kubectl",
        "sudo",
        "env",
        "cd",
        "pwd",
        "ls",
        "cat",
        "grep",
        "rg",
        "cp",
        "mv",
        "rm",
        "mkdir",
        "echo",
        "printf",
        "export",
        "chmod",
        "bash",
        "sh",
        "zsh",
        "swift",
        "xcrun",
        "xcodebuild",
        "gradle",
        "adb",
        "hdc",
        "gh",
        "sed",
        "awk",
        "tar",
        "systemctl",
        "rustc",
        "deno",
    ];
    first.starts_with('/')
        || COMMANDS.contains(&first)
        || second.starts_with("--")
        || matches!(
            (first, second),
            ("go", "test" | "run" | "build" | "mod" | "install")
                | ("make", "" | "test" | "build" | "install" | "clean")
                | ("find", "." | "/")
        )
        || first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        || [
            "let ",
            "const ",
            "var ",
            "fn ",
            "def ",
            "function ",
            "import ",
            "class ",
            "pub fn ",
            "use ",
            "return ",
            "print(",
            "console.log(",
            "//",
            "/*",
            "#include ",
        ]
        .iter()
        .any(|prefix| s.starts_with(prefix))
        || s.ends_with(['{', '}', ';']) && s.contains(['(', ')', '='])
}

#[derive(Default)]
struct Protected {
    fence: Option<(u8, usize)>,
    continuation: bool,
}

impl Protected {
    fn skip(&mut self, line: &str) -> bool {
        let s = line.trim();
        if let Some((ch, n)) = self.fence {
            if s.len() >= n && s.bytes().all(|b| b == ch) {
                self.fence = None;
            }
            return true;
        }
        if let Some(&ch @ (b'`' | b'~')) = s.as_bytes().first() {
            let n = s.bytes().take_while(|&b| b == ch).count();
            if n >= 3 {
                self.fence = Some((ch, n));
                return true;
            }
        }
        let skip =
            self.continuation || line.starts_with("    ") || line.starts_with('\t') || command(s);
        self.continuation = skip && s.ends_with('\\');
        skip || s.is_empty()
    }
}

struct Line<'a> {
    raw: &'a str,
    masked: String,
    literals: Vec<&'a str>,
}

pub(super) const MARKER: &str = "MUSTER_LITERAL_";

impl<'a> Line<'a> {
    fn new(raw: &'a str, skip: bool) -> Self {
        let mut line = Self {
            raw,
            masked: String::new(),
            literals: vec![],
        };
        if skip {
            return line;
        }
        let mut rest = raw.trim();
        while let Some(i) = rest.find(['`', 'M']) {
            if rest.as_bytes()[i] == b'M' && !rest[i..].starts_with(MARKER) {
                line.masked.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
                continue;
            }
            line.masked.push_str(&rest[..i]);
            rest = &rest[i..];
            let n = rest.bytes().take_while(|b| *b == b'`').count();
            let end = if n == 0 {
                rest.bytes()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                    .count()
            } else {
                rest[n..].find(&rest[..n]).map_or(rest.len(), |j| j + 2 * n)
            };
            line.masked
                .push_str(&format!("{MARKER}{}", line.literals.len()));
            line.literals.push(&rest[..end]);
            rest = &rest[end..];
        }
        line.masked.push_str(rest);
        line
    }

    fn needed(&self, draft: bool) -> bool {
        if draft {
            han(&self.masked)
        } else {
            self.masked
                .split(MARKER)
                .any(|s| s.chars().any(|c| c.is_alphabetic() && !is_han(c)))
        }
    }

    fn restore(&self, text: &str, output: &mut String) -> Option<()> {
        let mut fields = text.split(MARKER);
        output.push_str(&self.raw[..self.raw.len() - self.raw.trim_start().len()]);
        output.push_str(fields.next()?);
        for (i, literal) in self.literals.iter().enumerate() {
            let tail = fields.next()?.strip_prefix(&i.to_string())?;
            if tail.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            output.push_str(literal);
            output.push_str(tail);
        }
        if fields.next().is_some() || text.trim().is_empty() {
            return None;
        }
        output.push_str(&self.raw[self.raw.trim_end().len()..]);
        Some(())
    }
}

fn lines(source: &str, draft: bool) -> impl Iterator<Item = Line<'_>> {
    table::rows(source, !draft).flat_map(|row| {
        let raw = row.raw;
        let mut lines = Vec::new();
        let mut start = 0;
        if let table::Kind::Header(cells) | table::Kind::Body(cells) = row.kind {
            for cell in cells {
                if cell.start > start {
                    lines.push(Line::new(&raw[start..cell.start], true));
                }
                let text = &raw[cell.clone()];
                lines.push(Line::new(text, command(text)));
                start = cell.end;
            }
        }
        if start < raw.len() {
            lines.push(Line::new(&raw[start..], start > 0 || row.skip));
        }
        lines
    })
}

pub(super) fn needed(text: &str, draft: bool) -> bool {
    (!draft || han(text)) && lines(text, draft).any(|l| l.needed(draft))
}

pub(super) fn masked(text: &str, draft: bool) -> String {
    lines(text, draft)
        .filter(|l| l.needed(draft))
        .map(|l| l.masked)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn restore(source: &str, translated: &str, draft: bool) -> Option<String> {
    let mut result = String::new();
    let mut answers = translated.lines();
    for line in lines(source, draft) {
        if line.needed(draft) {
            line.restore(answers.next()?, &mut result)?;
        } else {
            result.push_str(line.raw);
        }
    }
    answers.next().is_none().then_some(result)
}

// Only split existing Markdown. Never send translated text to command discovery.
// Keep the full comparison for raw mode, including literal source fences.
pub(super) fn display(parts: &mut Vec<MessagePart>, chinese: &str, only: bool) {
    pair(parts, chinese);
    if !chinese.is_empty()
        && parts
            .iter()
            .any(|p| !p.chinese.is_empty() || !p.comparison.is_empty())
    {
        parts[0].raw_translation = chinese.into();
        parts[0].translation_only = only;
    }
}

pub(super) fn pair(parts: &mut Vec<MessagePart>, chinese: &str) {
    fn markdown() -> MessagePart {
        MessagePart {
            kind: "markdown".into(),
            ..Default::default()
        }
    }
    let mut translations = chinese.lines();
    let mut result: Vec<MessagePart> = Vec::new();
    for part in std::mem::take(parts) {
        if part.kind != "markdown" {
            translations.nth(part.text.lines().count() + 1);
            result.push(part);
            continue;
        }
        let mut paragraph = markdown();
        let mut table_ended = false;
        let mut rows = table::rows(&part.text, true).peekable();
        while let Some(row) = rows.next() {
            if matches!(row.kind, table::Kind::Header(_)) {
                if !paragraph.text.is_empty() {
                    result.push(std::mem::replace(&mut paragraph, markdown()));
                }
                let mut table = markdown();
                let mut changed = false;
                let mut valid = true;
                for line in std::iter::once(row).chain(std::iter::from_fn(|| {
                    rows.next_if(|r| matches!(r.kind, table::Kind::Divider | table::Kind::Body(_)))
                })) {
                    let other = translations.next().unwrap_or_default();
                    table.text.push_str(line.raw);
                    if let table::Kind::Body(src) | table::Kind::Header(src) = line.kind {
                        let cells = table::cells(other);
                        valid &= cells.len() == src.len();
                        changed |= line.raw.trim() != other.trim();
                        table.comparison.push(ComparisonRow {
                            cells: cells.into_iter().map(|c| other[c].to_owned()).collect(),
                        });
                    }
                }
                if !valid || !changed {
                    table.comparison.clear();
                }
                paragraph = table;
                table_ended = true;
                continue;
            }
            let raw = row.raw;
            let other = translations.next().unwrap_or_default();
            let after_table = std::mem::take(&mut table_ended);
            if raw.trim().is_empty() {
                if !paragraph.text.is_empty() {
                    paragraph.text.push_str(raw);
                    result.push(std::mem::replace(&mut paragraph, markdown()));
                }
                continue;
            }
            let separate = row.skip
                || [
                    "# ", "## ", "### ", "#### ", "##### ", "###### ", "- ", "* ", "+ ",
                ]
                .iter()
                .any(|p| raw.trim_start().starts_with(p));
            if (separate || after_table) && !paragraph.text.is_empty() {
                result.push(std::mem::replace(&mut paragraph, markdown()));
            }
            paragraph.text.push_str(raw);
            if !other.is_empty() {
                paragraph.chinese.push_str(other);
                paragraph.chinese.push('\n');
            }
            if separate {
                result.push(std::mem::replace(&mut paragraph, markdown()));
            }
        }
        if !paragraph.text.trim().is_empty() {
            result.push(paragraph);
        }
    }
    for part in &mut result {
        if part.chinese.trim() == part.text.trim() {
            part.chinese.clear();
        } else {
            part.chinese.truncate(part.chinese.trim_end().len());
        }
    }
    *parts = result;
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_proto::v1::AgentMessage;

    #[test]
    fn only_prose_is_translated_and_commands_keep_their_handles() {
        let source = "First paragraph.\nStill first.\n\nSecond paragraph.\n```sh\necho 'secret'\n```\nRun `git status` now.\n$ cargo test\n已完成。";
        assert_eq!(
            masked(source, false),
            "First paragraph.\nStill first.\nSecond paragraph.\nRun MUSTER_LITERAL_0 now."
        );
        let chinese = restore(
            source,
            "第一段。\n还是第一段。\n第二段。\n现在运行 MUSTER_LITERAL_0。",
            false,
        )
        .unwrap();
        let message = AgentMessage {
            id: "assistant".into(),
            role: "assistant".into(),
            kind: "text".into(),
            text: source.into(),
            ..Default::default()
        };
        let mut parts = muster_terminal::commands::parts(&message, true);
        let code = parts[1].clone();
        assert!(!code.command_id.is_empty());
        pair(&mut parts, &chinese);
        assert_eq!(parts[0].text, "First paragraph.\nStill first.\n\n");
        assert_eq!(parts[0].chinese, "第一段。\n还是第一段。");
        assert_eq!(parts[1].chinese, "第二段。");
        assert_eq!(parts[2], code);
        assert_eq!(parts[3].chinese, "现在运行 `git status`。");
        assert_eq!(parts[4].text, "$ cargo test\n");
        assert!(parts[4..].iter().all(|p| p.chinese.is_empty()));
    }

    #[test]
    fn long_drafts_and_replies_restore_every_literal_and_reject_a_missing_last_line() {
        let source = (0..700)
            .map(|i| {
                format!("检查编号 {i} 的变量 `field_{i}`。\n\n~~~sh\nprintf 'value-{i}'\n~~~\n")
            })
            .collect::<String>();
        assert!(source.len() > 32 * 1024);
        let masked_draft = masked(&source, true);
        assert_eq!(masked_draft.lines().count(), 700);
        assert!(!masked_draft.contains("printf"));
        let output = (0..700)
            .map(|i| format!("Check number {i} for MUSTER_LITERAL_0."))
            .collect::<Vec<_>>()
            .join("\n");
        let english = restore(&source, &output, true).unwrap();
        assert!(english.contains("Check number 699 for `field_699`."));
        assert_eq!(english.matches("printf").count(), 700);
        assert_eq!(masked(&english, false), output);
        assert_eq!(restore(&english, &masked_draft, false).unwrap(), source);
        let (short, _) = output.rsplit_once('\n').unwrap();
        assert!(restore(&source, short, true).is_none());
    }

    #[test]
    fn pending_paragraphs_keep_their_table_and_slots_when_translation_arrives() {
        let text = "First paragraph.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nLast line.";
        let message = AgentMessage {
            text: text.into(),
            ..Default::default()
        };
        let mut pending = muster_terminal::commands::parts(&message, false);
        let mut translated = pending.clone();
        pair(&mut pending, "");
        pair(
            &mut translated,
            &restore(text, "第一段。\n甲\n乙\n最后一行。", false).unwrap(),
        );
        assert_eq!(pending.len(), 3);
        assert_eq!(pending[1].text.lines().count(), 4);
        assert_eq!(translated[2].chinese, "最后一行。");
        assert!(pending[1].comparison.is_empty());
        assert_eq!(translated[1].comparison[0].cells, ["甲", "乙"]);
        assert_eq!(translated[1].comparison[1].cells, ["1", "2"]);
        for (a, b) in pending.iter().zip(&translated) {
            assert_eq!(a.text, b.text);
        }
    }

    #[test]
    fn comparison_cells_preserve_literals_and_never_create_commands() {
        let source = "Name | Value | Note\n:---|---:|:-:\nSystem | `a|b` | left\\|right\nTotal | 25 | git status\nAfter\n~~~sh\n| skip |\n|---|\n~~~";
        assert_eq!(
            masked(source, false),
            "Name\nValue\nNote\nSystem\nleft\\|right\nTotal\nAfter"
        );
        let chinese = restore(source, "名称\n数值\n备注\n系统\n左右\n总计\n后文", false).unwrap();
        let mut parts = vec![MessagePart {
            kind: "markdown".into(),
            text: source.into(),
            ..Default::default()
        }];
        pair(&mut parts, &chinese);
        assert_eq!(parts[0].comparison[1].cells, ["系统", "`a|b`", "左右"]);
        assert_eq!(parts[0].comparison[2].cells, ["总计", "25", "git status"]);
        assert_eq!(parts[1].chinese, "后文");
        assert!(parts.iter().all(|p| p.command_id.is_empty()));
        assert!(!needed("| 中文 |\n|---|\n| 草稿 |", true));
    }

    #[test]
    fn draft_literals_are_exact_and_malformed_results_fail_closed() {
        let input = "请比较 `a` 和 `b`。\r\n\r\ngit commit -m '测试'\r\n~~~rust\n// 中文\n~~~\nKeep this intact.";
        assert_eq!(
            masked(input, true),
            "请比较 MUSTER_LITERAL_0 和 MUSTER_LITERAL_1。"
        );
        let good = "Compare MUSTER_LITERAL_0 and MUSTER_LITERAL_1.";
        assert_eq!(
            restore(input, good, true).unwrap(),
            input.replacen("请比较 `a` 和 `b`。", "Compare `a` and `b`.", 1)
        );
        for bad in [
            "Compare.",
            "MUSTER_LITERAL_1 MUSTER_LITERAL_0",
            "MUSTER_LITERAL_0 MUSTER_LITERAL_1\nextra",
        ] {
            assert!(restore(input, bad, true).is_none());
        }
    }

    #[test]
    fn code_only_and_incomplete_streams_stay_local() {
        for source in [
            "    fn run() {}",
            "cargo test",
            "$ tool --verbose",
            "git status",
            "./check",
            "tool --help",
            "```bash\necho hello",
            "~~~\nEnglish text\n~~~",
            "`git diff`",
            "const x = 42;",
            "curl https://example.invalid \\\n -o output",
        ] {
            assert!(!needed(source, false), "{source}");
        }
        assert!(needed("修改 MUSTER_LITERAL_1 的说明", true));
        assert!(!needed("echo '中文'", true));
        assert!(!needed("已完成 `git status`。", false));
    }
}
