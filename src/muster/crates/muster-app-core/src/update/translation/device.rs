//! Platform translation consumes only the selected prose, never a host route,
//! glossary, translation history, file identity or persistent cache key.
use super::*;
use std::ops::Range;
use tokio::sync::oneshot;

fn failure() -> Error {
    Error::Invalid(muster_agent::display!(voice::SYSTEM_TRANSLATION_FAILED))
}

// Leave literal placeholders, line boundaries and surrounding Markdown
// punctuation in Rust. Do not count on a system translator copying tokens.
fn spans(text: &str, rule: impl Into<prose::Rule>) -> Vec<Range<usize>> {
    let rule = rule.into();
    let mut ranges = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        loop {
            let (piece, tail) = rest
                .split_once(prose::MARKER)
                .map_or((rest, None), |(a, b)| (a, Some(b)));
            let prose = piece.trim_matches(|c: char| !c.is_alphanumeric());
            if rule.accepts(prose) {
                let start = prose.as_ptr() as usize - text.as_ptr() as usize;
                ranges.push(start..start + prose.len());
            }
            let Some(tail) = tail else { break };
            rest = tail.trim_start_matches(|c: char| c.is_ascii_digit());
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
        let answer = answer.trim();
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
