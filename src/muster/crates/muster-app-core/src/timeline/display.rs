//! Apply the reader's local preferences to a bounded timeline. History,
//! receipts and the trace remain untouched. Live status is added afterwards.
use super::*;
use muster_proto::{
    app::{WorkDisplay, work_display::Style},
    v1::AgentWorkSpan,
};
use std::collections::HashMap;

fn intermediate(b: &ChatBlock) -> bool {
    match b.kind.as_str() {
        "reasoning" | "activity" => true,
        "message" => b.message.as_ref().is_some_and(|m| {
            m.role == "assistant"
                && m.kind == "text"
                && m.phase != "final_answer"
                && (!b.completed || !m.phase.is_empty())
        }),
        _ => false,
    }
}

fn expand(b: &mut ChatBlock) {
    if matches!(
        b.kind.as_str(),
        "working" | "reasoning" | "activity" | "diff"
    ) {
        b.default_expanded = true;
    }
    b.children.iter_mut().for_each(expand);
}

fn preview(group: &ChatBlock, style: Style) -> Vec<ChatActivityRow> {
    let mut rows = Vec::new();
    for child in &group.children {
        if child.kind == "activity" {
            for row in &child.activity_rows {
                if style == Style::Issues
                    && !matches!(row.status.as_str(), "failed" | "interrupted")
                {
                    continue;
                }
                if style == Style::ChangesAndChecks
                    && row.category != "shell"
                    && !matches!(row.status.as_str(), "failed" | "interrupted")
                {
                    continue;
                }
                rows.push(ChatActivityRow {
                    id: row.id.clone(),
                    title: row.title.clone(),
                    status: row.status.clone(),
                    ..Default::default()
                });
            }
        } else if matches!(style, Style::LatestStep | Style::StepList) {
            let title = if child.title.is_empty() {
                child
                    .message
                    .as_ref()
                    .map(|m| compact_label(&m.text))
                    .unwrap_or_default()
            } else {
                child.title.clone()
            };
            if !title.is_empty() {
                rows.push(ChatActivityRow {
                    id: child.id.clone(),
                    title,
                    ..Default::default()
                });
            }
        }
    }
    if style == Style::LatestStep && rows.len() > 1 {
        rows.drain(..rows.len() - 1);
    }
    rows
}

fn compact(group: &mut ChatBlock, style: Style, outline: Option<(u64, &AgentWorkSpan)>) -> bool {
    group.default_expanded = false;
    if style != Style::OneLine {
        group.step_preview = preview(group, style);
    }
    if style == Style::LatestStep {
        return true;
    }
    if style == Style::StepList {
        group.title = t!(timeline::WORK_STEPS, count = group.step_preview.len());
        return true;
    }
    let records = group
        .children
        .iter()
        .flat_map(|b| b.message.iter().chain(&b.activity));
    let facts = outline
        .and_then(|(_, span)| span.facts)
        .unwrap_or_else(|| outline::work_facts(records.clone()));
    let unavailable =
        !group.details.is_empty() && outline.is_none_or(|(_, span)| span.facts.is_none());
    let mut parts = vec![];
    if facts.issues > 0 {
        parts.push(t!(timeline::WORK_ISSUES, count = facts.issues));
    }
    if style == Style::Issues && !unavailable && parts.is_empty() {
        return false;
    }
    if unavailable && style != Style::OneLine {
        parts.push(t!(timeline::WORK_UNAVAILABLE));
    }
    if style == Style::OneLine {
        let (start, end) = outline
            .map(|(start, s)| (start, s.end_unix))
            .unwrap_or_else(|| {
                let mut times = records.clone().map(|m| m.ts_unix).filter(|t| *t > 0);
                (times.next().unwrap_or(0), times.next_back().unwrap_or(0))
            });
        if start > 0 && end > start {
            parts.push(t!(timeline::WORK_SECONDS, count = end - start));
        }
        if facts.calls == 0 {
            let count = outline.map_or_else(|| records.count(), |(_, span)| span.count as usize);
            parts.push(t!(timeline::WORK_RECORDS, count = count));
        }
    }
    if style != Style::Issues {
        if facts.commands > 0 {
            parts.push(if facts.commands == 1 {
                t!(timeline::COMMAND, count = 1)
            } else {
                t!(timeline::COMMANDS, count = facts.commands)
            });
        }
        if style == Style::OneLine && facts.calls > facts.commands {
            let count = facts.calls - facts.commands;
            parts.push(if count == 1 {
                t!(timeline::TOOL_CALL, count = count)
            } else {
                t!(timeline::TOOL_CALLS, count = count)
            });
        }
        if facts.completed_commands > 0 {
            parts.push(t!(
                timeline::WORK_COMMANDS_DONE,
                count = facts.completed_commands
            ));
        }
        if style == Style::ChangesAndChecks {
            if parts.is_empty() {
                return false;
            }
            parts.insert(0, t!(timeline::WORK_CHECKS));
        }
    }
    if !parts.is_empty() {
        group.title = parts.join(" · ");
    }
    true
}

// Codex interleaves recorded reasoning with its tools. Keep one stable
// disclosure per continuous run, including CLI records outside a work group.
// Activity rows were already paired by provider ID. Preserve their order.
fn codex_steps(blocks: &mut Vec<ChatBlock>, display: WorkDisplay) {
    let candidate = |b: &ChatBlock| {
        let style = if b.completed {
            display.worked()
        } else {
            display.working()
        };
        style == Style::CollapseCommands
            && (b.kind == "activity" || (b.kind == "reasoning" && b.message.is_some()))
    };
    let mut input = std::mem::take(blocks).into_iter().peekable();
    while let Some(mut first) = input.next() {
        if first.kind == "working" {
            codex_steps(&mut first.children, display);
        }
        if !candidate(&first)
            || !input
                .peek()
                .is_some_and(|next| candidate(next) && next.completed == first.completed)
        {
            blocks.push(first);
            continue;
        }
        let mut group = ChatBlock {
            id: if first.kind == "activity" {
                first.id.clone()
            } else {
                format!("activity:{}", first.id)
            },
            kind: "activity".into(),
            completed: first.completed,
            ..Default::default()
        };
        let mut reasoning = false;
        let mut step = Some(first);
        while let Some(mut b) = step {
            if b.kind == "reasoning" {
                let message = b.message.take().expect("reasoning candidate has text");
                reasoning = true;
                group.activity_rows.push(ChatActivityRow {
                    id: b.id,
                    title: b.title,
                    category: "reasoning".into(),
                    detail: message.text,
                    ..Default::default()
                });
            } else {
                group.activity.append(&mut b.activity);
                group.activity_rows.append(&mut b.activity_rows);
            }
            step = input.next_if(|b| candidate(b) && b.completed == group.completed);
        }
        let mut titles = Vec::new();
        if reasoning {
            titles.push(muster_i18n::text(k::timeline::REASONING).to_owned());
        }
        if !group.activity.is_empty() {
            let (summary, commands) = activity_summary(&group.activity);
            titles.push(summary);
            group.default_expanded = !reasoning && !commands;
        }
        group.title = titles.join(" · ");
        blocks.push(group);
    }
}

// Claude and DSH emit separate thinking blocks. A Bash call between file
// reads should not hide the reads. Split only after matching results, so
// parallel calls retain their own output even when results arrive reversed.
fn separate_commands(blocks: &mut Vec<ChatBlock>, display: WorkDisplay) {
    for mut b in std::mem::take(blocks) {
        if b.kind == "working" {
            separate_commands(&mut b.children, display);
        }
        let style = if b.completed {
            display.worked()
        } else {
            display.working()
        };
        let shell = |row: &ChatActivityRow| row.category == "shell";
        if style != Style::CollapseCommands
            || b.kind != "activity"
            || !b
                .activity_rows
                .windows(2)
                .any(|w| shell(&w[0]) != shell(&w[1]))
        {
            blocks.push(b);
            continue;
        }
        let begin = blocks.len();
        let mut by_row = HashMap::new();
        let mut previous = None;
        for row in b.activity_rows {
            let command = shell(&row);
            if previous != Some(command) {
                blocks.push(ChatBlock {
                    id: if previous.is_none() {
                        b.id.clone()
                    } else {
                        format!("activity:{}", row.id)
                    },
                    kind: "activity".into(),
                    default_expanded: !command,
                    completed: b.completed,
                    ..Default::default()
                });
                previous = Some(command);
            }
            by_row.insert(row.id.clone(), blocks.len() - 1);
            blocks.last_mut().unwrap().activity_rows.push(row);
        }
        let mut calls = HashMap::new();
        for m in b.activity {
            // Only a paired result has no separate display row.
            let index = by_row
                .get(&m.id)
                .or_else(|| calls.get(&m.tool_call_id))
                .copied()
                .unwrap_or(begin);
            if m.kind == "tool_call" {
                calls.insert(m.tool_call_id.clone(), index);
            }
            blocks[index].activity.push(m);
        }
        for group in &mut blocks[begin..] {
            group.title = activity_summary(&group.activity).0;
        }
    }
}

pub(crate) fn apply_display(
    blocks: &mut Vec<ChatBlock>,
    display: WorkDisplay,
    messages: &[AgentMessage],
    provider: &str,
) {
    match provider {
        "codex" | "codex-cli" => codex_steps(blocks, display),
        "claude" | "claude-cli" | "deepseek" => separate_commands(blocks, display),
        _ => {}
    }
    let spans: std::collections::HashMap<_, _> = messages
        .iter()
        .filter_map(|m| {
            let span = m.work.as_ref()?;
            Some((outline::group_id(span), (m.ts_unix, span)))
        })
        .collect();
    let mut input = std::mem::take(blocks).into_iter().peekable();
    while let Some(mut b) = input.next() {
        let style = if b.completed {
            display.worked()
        } else {
            display.working()
        };
        match style {
            Style::ShowAll => expand(&mut b),
            Style::CollapseCommands => {
                // A closed outline never mounts the lazy detail loader. Open
                // the turn, keeping each nested disclosure's own default.
                if b.kind == "working" {
                    b.default_expanded = true;
                }
            }
            Style::FinalOnly => {
                if intermediate(&b) || matches!(b.kind.as_str(), "working" | "diff" | "summary") {
                    continue;
                }
            }
            _ => {
                // CLI supplies adjacent events. Stop at every answer, notice,
                // interaction or prompt, even without a usage footer.
                if intermediate(&b) {
                    let mut group = ChatBlock {
                        id: format!("working:{}", b.id),
                        kind: "working".into(),
                        title: muster_i18n::text(if b.completed {
                            k::timeline::WORKED
                        } else {
                            k::timeline::WORKING
                        })
                        .into(),
                        completed: b.completed,
                        children: vec![b],
                        ..Default::default()
                    };
                    while let Some(child) =
                        input.next_if(|n| n.completed == group.completed && intermediate(n))
                    {
                        group.children.push(child);
                    }
                    b = group;
                }
                match b.kind.as_str() {
                    "working" => {
                        let span = spans.get(&b.id).copied();
                        if !compact(&mut b, style, span) {
                            continue;
                        }
                    }
                    "summary" => {
                        if style != Style::ChangesAndChecks
                            || !b
                                .message
                                .as_ref()
                                .and_then(|m| m.usage.as_ref())
                                .is_some_and(|u| !u.changes.is_empty() || u.changes_incomplete)
                        {
                            continue;
                        }
                        b.changes_only = true;
                    }
                    "diff" if style != Style::ChangesAndChecks => continue,
                    _ => {}
                }
            }
        }
        blocks.push(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tool(id: &str, status: &str) -> AgentMessage {
        AgentMessage {
            id: id.into(),
            tool_call_id: id.into(),
            role: "assistant".into(),
            kind: "tool_call".into(),
            tool_name: "Bash".into(),
            tool_status: status.into(),
            text: format!("check {id}"),
            ..Default::default()
        }
    }
    fn display(
        style: Style,
        mut blocks: Vec<ChatBlock>,
        messages: &[AgentMessage],
    ) -> Vec<ChatBlock> {
        apply_display(
            &mut blocks,
            WorkDisplay {
                working: style as i32,
                worked: style as i32,
            },
            messages,
            "claude",
        );
        blocks
    }
    #[test]
    fn codex_folds_interleaved_reasoning_and_commands_between_prose_boundaries() {
        let thought = |id: &str| ChatBlock {
            id: id.into(),
            kind: "reasoning".into(),
            title: "Reasoning".into(),
            message: Some(AgentMessage {
                id: id.into(),
                phase: "reasoning".into(),
                text: format!("step {id}"),
                ..Default::default()
            }),
            ..Default::default()
        };
        let activity = |id: &str| {
            let mut v = vec![];
            flush(
                &mut vec![tool(id, "completed")],
                Some(id.into()),
                false,
                &mut v,
            );
            v.pop().unwrap()
        };
        let steps = vec![
            activity("a"),
            thought("b"),
            thought("c"),
            activity("d"),
            ChatBlock {
                kind: "message".into(),
                id: "prose".into(),
                ..Default::default()
            },
            thought("e"),
            activity("f"),
        ];
        let prefs = WorkDisplay {
            working: Style::CollapseCommands as i32,
            worked: Style::CollapseCommands as i32,
        };
        for provider in ["codex", "codex-cli", "claude", "claude-cli", "deepseek"] {
            let mut v = if provider == "codex-cli" {
                steps.clone()
            } else {
                vec![ChatBlock {
                    kind: "working".into(),
                    completed: true,
                    children: steps.clone(),
                    ..Default::default()
                }]
            };
            apply_display(&mut v, prefs, &[], provider);
            let rows = if provider == "codex-cli" {
                &v
            } else {
                &v[0].children
            };
            if matches!(provider, "claude" | "claude-cli" | "deepseek") {
                assert_eq!(rows, &steps);
                continue;
            }
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].id, "activity:a");
            assert!(!rows[0].default_expanded);
            assert_eq!(rows[0].activity.len(), 2);
            assert_eq!(rows[0].activity_rows.len(), 4);
            assert_eq!(rows[0].activity_rows[1].detail, "step b");
            assert_eq!(rows[0].activity_rows[2].category, "reasoning");
            assert_eq!(rows[1].id, "prose");
            assert_eq!(rows[2].activity_rows.len(), 2);
            assert!(!rows[2].default_expanded);
        }
    }

    #[test]
    fn claude_and_dsh_do_not_fold_reads_into_commands_or_swap_parallel_results() {
        let mut read = tool("read", "completed");
        read.tool_name = "Read".into();
        let shell = tool("shell", "completed");
        let result = |t: &AgentMessage| AgentMessage {
            id: format!("result-{}", t.id),
            kind: "tool_result".into(),
            text: format!("out-{}", t.id),
            ..t.clone()
        };
        let records = vec![read.clone(), shell.clone(), result(&shell), result(&read)];
        for provider in ["claude", "claude-cli", "deepseek", "codex", "codex-cli"] {
            let mut blocks = vec![];
            flush(
                &mut records.clone(),
                Some(read.id.clone()),
                true,
                &mut blocks,
            );
            let prefs = WorkDisplay {
                worked: Style::CollapseCommands as i32,
                ..Default::default()
            };
            apply_display(&mut blocks, prefs, &records, provider);
            if provider.starts_with("codex") {
                assert_eq!(blocks.len(), 1);
                assert!(!blocks[0].default_expanded);
            } else {
                assert_eq!(blocks.len(), 2);
                assert!(blocks[0].default_expanded);
                assert!(!blocks[1].default_expanded);
                assert_eq!(blocks[0].activity_rows[0].output, "out-read");
                assert_eq!(blocks[1].activity_rows[0].output, "out-shell");
                assert_eq!(blocks[0].activity[1].id, "result-read");
            }
        }
    }

    #[test]
    fn collapse_commands_opens_the_turn_before_and_after_loading_steps() {
        let command = tool("command", "completed");
        let prose = AgentMessage {
            id: "comment".into(),
            role: "assistant".into(),
            kind: "text".into(),
            phase: "commentary".into(),
            text: "Checking the result".into(),
            ..Default::default()
        };
        let stub = outline::stub(&[&prose, &command], vec![1]);
        for records in [vec![stub], vec![prose.clone()], vec![prose, command]] {
            let blocks = for_session(&records, false, false);
            let view = display(Style::CollapseCommands, blocks.clone(), &records);
            let turn = &view[0];
            assert_eq!(turn.kind, "working");
            assert!(turn.completed && turn.default_expanded);
            if records[0].work.is_some() {
                assert_eq!(turn.details, "unloaded");
            } else {
                assert_eq!(turn.children[0].kind, "message");
                if records.len() == 2 {
                    assert_eq!(turn.children[1].kind, "activity");
                    assert!(!turn.children[1].default_expanded);
                }
            }
            assert!(!display(Style::OneLine, blocks, &records)[0].default_expanded);
        }
    }
    #[test]
    fn live_preview_follows_the_last_tool_and_retains_expandable_steps() {
        let records = [tool("a", "failed"), tool("b", "running")];
        for cli in [false, true] {
            let blocks = for_session(&records, true, cli);
            for (style, ids) in [
                (Style::LatestStep, vec!["b"]),
                (Style::StepList, vec!["a", "b"]),
                (Style::Issues, vec!["a"]),
            ] {
                let view = display(style, blocks.clone(), &records);
                assert_eq!(view.len(), 1);
                let group = &view[0];
                assert!(!group.default_expanded);
                assert_eq!(
                    group
                        .step_preview
                        .iter()
                        .map(|r| r.id.as_str())
                        .collect::<Vec<_>>(),
                    ids
                );
                assert_eq!(group.children[0].activity_rows.len(), 2);
                assert!(
                    group
                        .step_preview
                        .iter()
                        .all(|r| r.detail.is_empty() && r.output.is_empty())
                );
            }
        }
    }
    #[test]
    fn outline_reports_results_before_loading_details_and_never_guesses_success() {
        let mut records = [
            tool("a", "running"),
            tool("b", "interrupted"),
            tool("c", ""),
        ];
        records[0].ts_unix = 11;
        records[2].ts_unix = 26;
        let mut result = tool("a", "completed");
        result.id = "result".into();
        result.kind = "tool_result".into();
        let span = [&records[0], &result, &records[1], &records[2]];
        let stub = outline::stub(&span, vec![1]);
        let facts = stub.work.as_ref().unwrap().facts.unwrap();
        assert_eq!(
            (facts.commands, facts.completed_commands, facts.issues),
            (3, 1, 1)
        );
        let messages = [stub];
        let blocks = for_session(&messages, false, false);
        for style in [Style::OneLine, Style::ChangesAndChecks, Style::Issues] {
            let view = display(style, blocks.clone(), &messages);
            assert_eq!(view[0].details, "unloaded");
            assert!(
                view[0]
                    .title
                    .contains(&t!(timeline::WORK_ISSUES, count = 1))
            );
            if style == Style::OneLine {
                assert!(
                    view[0]
                        .title
                        .contains(&t!(timeline::WORK_SECONDS, count = 15))
                );
                assert!(view[0].title.contains(&t!(timeline::COMMANDS, count = 3)));
            }
        }
    }
    #[test]
    fn review_keeps_file_changes_and_command_outcomes_without_usage() {
        let mut footer = AgentMessage {
            id: "footer".into(),
            kind: "turn_summary".into(),
            role: "system".into(),
            ..Default::default()
        };
        footer.usage = Some(muster_proto::v1::TurnUsage {
            changes: vec![Default::default()],
            ..Default::default()
        });
        let records = [tool("test", "completed"), footer];
        for cli in [true, false] {
            let view = display(
                Style::ChangesAndChecks,
                for_session(&records, false, cli),
                &records,
            );
            assert_eq!(view[0].step_preview[0].status, "completed");
            assert!(view[1].changes_only);
            assert_eq!(view[1].id, "footer");
        }
    }
}
