//! Platform translation consumes only the selected prose, never a host route,
//! glossary, translation history, file identity or persistent cache key.
use super::*;
use std::ops::Range;
use tokio::sync::oneshot;

fn failure() -> Error {
    Error::Invalid(muster_agent::display!(voice::SYSTEM_TRANSLATION_FAILED))
}

// Skip balanced Markdown labels and destinations, including escaped brackets
// and parentheses in file names. Keep an unfinished link intact while editing.
fn balanced(text: &str, open: char, close: char) -> usize {
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return i + c.len_utf8();
            }
        }
    }
    text.len()
}

fn literal_len(rest: &str) -> usize {
    if let Some(tail) = rest.strip_prefix(prose::MARKER) {
        return rest.len() - tail.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    }
    if rest.starts_with('[') {
        let label = balanced(rest, '[', ']');
        let tail = &rest[label..];
        return if tail.starts_with('(') {
            label + balanced(tail, '(', ')')
        } else {
            label
        };
    }
    if rest.starts_with("https://") || rest.starts_with("http://") {
        return rest
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '。' | '，' | '！' | '？'))
            .unwrap_or(rest.len());
    }
    if rest.starts_with('*') {
        return 1;
    }
    if rest.starts_with("__") || rest.starts_with("~~") {
        return 2;
    }
    0
}

// Only send prose. Translators can move markup and even rewrite link targets.
fn spans(text: &str, rule: impl Into<prose::Rule>) -> Vec<Range<usize>> {
    let rule = rule.into();
    let mut ranges = Vec::new();
    for line in text.lines() {
        let mut start = 0;
        let mut cursor = 0;
        while cursor < line.len() {
            let rest = &line[cursor..];
            let skip = literal_len(rest);
            if skip == 0 {
                cursor += rest.chars().next().unwrap().len_utf8();
                if cursor < line.len() {
                    continue;
                }
            }
            let piece = &line[start..cursor];
            let prose = piece.trim_matches(|c: char| !c.is_alphanumeric());
            if rule.accepts(prose) {
                let start = prose.as_ptr() as usize - text.as_ptr() as usize;
                ranges.push(start..start + prose.len());
            }
            cursor += skip;
            start = cursor;
        }
    }
    ranges
}

fn restore(text: &str, spans: &[Range<usize>], answers: &[String]) -> ResultReply {
    if spans.is_empty() || answers.len() != spans.len() {
        return Err(failure());
    }
    let mut output = String::new();
    let mut end = 0;
    for (span, answer) in spans.iter().zip(answers) {
        // Apple can add a full stop to a fragment. The source already owns
        // punctuation at the boundary with the next literal or sentence end.
        let suffix = &text[span.end..];
        let mut answer = answer.trim();
        if !suffix.is_empty()
            && !suffix.starts_with('\n')
            && let Some(stem) = answer.strip_suffix(['.', '。'])
            && !stem.ends_with('.')
            && !stem
                .rsplit_once('.')
                .is_some_and(|(_, word)| word.len() == 1)
        {
            answer = stem.trim_end();
        }
        if answer.is_empty()
            || answer.contains(['\n', '\r', '\0'])
            || answer.contains(prose::MARKER)
        {
            return Err(failure());
        }
        output.push_str(&text[end..span.start]);
        output.push_str(answer);
        end = span.end;
    }
    output.push_str(&text[end..]);
    Ok(LlmReply {
        text: output,
        ..Default::default()
    })
}

pub(super) async fn translate(tx: mpsc::UnboundedSender<Loop>, request: LlmRequest) -> ResultReply {
    let prefs = app::TranslationPreferences {
        reply_to_english: request.action() == Action::TranslateToEnglish,
        draft_to_chinese: request.action() == Action::TranslateDraftToChinese,
        ..Default::default()
    };
    let rule = prose::Rule::for_action(request.action(), prefs).ok_or_else(failure)?;
    let to_english = rule.english;
    let ranges = spans(&request.text, rule);
    if ranges.is_empty() {
        return Err(failure());
    }
    let request_data = app::DeviceTranslation {
        to_english,
        segments: ranges
            .iter()
            .map(|r| request.text[r.clone()].to_owned())
            .collect(),
    };
    let (reply, rx) = oneshot::channel();
    tx.send(loop_message(Msg::DeviceTranslation(request_data, reply)))
        .map_err(|_| failure())?;
    let result = rx.await.map_err(|_| failure())?;
    if !result.ok {
        return Err(failure());
    }
    let translated = app::DeviceTranslation::decode(&*result.data).map_err(|_| failure())?;
    if translated.to_english != to_english {
        return Err(failure());
    }
    let reply = restore(&request.text, &ranges, &translated.segments)?;
    if rule.draft && (reply.text.trim() == request.text.trim() || to_english == han(&reply.text)) {
        return Err(failure());
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn system_draft_round_trip_requires_a_complete_english_answer_and_no_gateway() {
        for (candidate, success) in [("Check", true), ("检查", false), ("", false)] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let request = LlmRequest {
                action: Action::TranslateDraft as i32,
                text: "检查 `pwd`".into(),
                ..Default::default()
            };
            let translate = retry::run(retry::Control::default(), request, |r| {
                translate(tx.clone(), r)
            });
            let shell = async {
                let Some(Loop::Msg(msg)) = rx.recv().await else {
                    panic!("missing device request")
                };
                let Msg::DeviceTranslation(mut data, reply) = *msg else {
                    panic!("expected only a local translation")
                };
                assert!(data.to_english);
                assert_eq!(data.segments, ["检查"]);
                data.segments = vec![candidate.into()];
                reply
                    .send(app::EffectResult {
                        ok: true,
                        data: data.encode_to_vec(),
                        ..Default::default()
                    })
                    .unwrap();
            };
            let (result, ()) = tokio::join!(translate, shell);
            if success {
                assert_eq!(result.unwrap().text, "Check `pwd`");
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[tokio::test]
    async fn system_translation_distinguishes_purpose_from_target() {
        let prefs = app::TranslationPreferences {
            draft_to_chinese: true,
            reply_to_english: true,
            ..Default::default()
        };
        for (action, source, expected, to_english) in [
            (Action::TranslateDraftToChinese, "Check", "检查", false),
            (Action::TranslateToEnglish, "检查", "Check", true),
        ] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let request = LlmRequest {
                action: action as i32,
                text: source.into(),
                ..Default::default()
            };
            let control = retry::Control {
                preferences: prefs,
                ..Default::default()
            };
            let work = retry::run(control, request, |r| translate(tx.clone(), r));
            let shell = async {
                let Some(Loop::Msg(msg)) = rx.recv().await else {
                    panic!("missing effect")
                };
                let Msg::DeviceTranslation(mut data, reply) = *msg else {
                    panic!("unexpected gateway call")
                };
                assert_eq!(data.to_english, to_english);
                assert_eq!(data.segments, [source]);
                data.segments = vec![expected.into()];
                reply
                    .send(app::EffectResult {
                        ok: true,
                        data: data.encode_to_vec(),
                        ..Default::default()
                    })
                    .unwrap();
            };
            let (result, ()) = tokio::join!(work, shell);
            assert_eq!(result.unwrap().text, expected);
        }
    }

    #[test]
    fn system_translation_skips_target_language_sentences_in_both_directions() {
        let source = "Muster 已支持 iOS。Check `status` now.\n\nAPI 已就绪。";
        for (draft, expected) in [
            (false, vec!["Check", "now"]),
            (true, vec!["Muster 已支持 iOS", "API 已就绪"]),
        ] {
            let masked = prose::masked(source, draft);
            let pieces: Vec<_> = spans(&masked, draft)
                .into_iter()
                .map(|r| &masked[r])
                .collect();
            assert_eq!(pieces, expected);
        }
        assert!(spans("已检查 macOS。", false).is_empty());
        assert!(spans("Already in English.", true).is_empty());
    }

    #[test]
    fn system_translation_preserves_links_and_interior_markup() {
        let source = "Updated the **desktop preview** notes in [preview.md](docs/a(b)/preview.md).\nSee <https://example.org/guide> and ![plot](plot.png).";
        let ranges = spans(source, false);
        assert_eq!(
            ranges
                .iter()
                .map(|r| &source[r.clone()])
                .collect::<Vec<_>>(),
            ["Updated the", "desktop preview", "notes in", "See", "and"]
        );
        let answers = ["更新了。", "桌面预览", "笔记，见", "查看", "和"].map(String::from);
        let output = restore(source, &ranges, &answers).unwrap();
        assert_eq!(
            output.text,
            "更新了 **桌面预览** 笔记，见 [preview.md](docs/a(b)/preview.md).\n查看 <https://example.org/guide> 和 ![plot](plot.png)."
        );
    }

    #[test]
    fn system_translation_drops_added_stops_before_literals_and_original_stops() {
        let source = "请打开文件 `sample.rs`。再检查。";
        let masked = prose::masked(source, true);
        let ranges = spans(&masked, true);
        let answers = ["Please open the file.", "Check again."].map(String::from);
        let output = restore(&masked, &ranges, &answers).unwrap();
        assert_eq!(
            prose::restore(source, &output.text, true).unwrap(),
            "Please open the file `sample.rs`。Check again。"
        );
        assert!(restore(&masked, &ranges, &[".".into(), "Check".into()]).is_err());
    }

    #[test]
    fn system_translation_keeps_markdown_and_inline_code_and_validates_shape() {
        let source = "**Choosing group slots**\n\nUse `git status` now.\n\n~~~sh\ngit status\n~~~";
        let masked = prose::masked(source, false);
        let ranges = spans(&masked, false);
        assert_eq!(
            ranges
                .iter()
                .map(|r| &masked[r.clone()])
                .collect::<Vec<_>>(),
            ["Choosing group slots", "Use", "now"]
        );
        let output = restore(
            &masked,
            &ranges,
            &["选择分组".into(), "使用".into(), "现在".into()],
        )
        .unwrap();
        assert_eq!(
            prose::restore(source, &output.text, false).unwrap(),
            "**选择分组**\n\n使用 `git status` 现在.\n\n~~~sh\ngit status\n~~~"
        );
        assert!(restore(&masked, &ranges, &["缺少条目".into()]).is_err());
        assert!(
            restore(
                &masked,
                &ranges,
                &["额外\n行".into(), "使用".into(), "现在".into()]
            )
            .is_err()
        );
    }
}
