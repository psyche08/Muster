//! Apply the reader's local preferences to a bounded timeline. History,
//! receipts and the trace remain untouched. Live status is added afterwards.
use super::*;
use muster_proto::{
    app::{
        WorkDisplay,
        work_display::{Presentation, Rows, Style},
    },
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

fn present(block: &mut ChatBlock, mode: Presentation) {
    block.set_presentation(mode);
    block.default_expanded = mode == Presentation::Expanded;
}

fn activity_mode(rows: Rows, category: &str) -> Presentation {
    match category {
        "shell" => rows.commands(),
        "search" => rows.searches(),
        "read" => rows.reads(),
        _ => rows.tools(),
    }
}

// Providers have already identified their public reasoning and matched tool
// results. Split only the projection, never move a result between calls.
fn present_rows(blocks: &mut Vec<ChatBlock>, rows: Rows) {
    for mut b in std::mem::take(blocks) {
        match b.kind.as_str() {
            "working" => present_rows(&mut b.children, rows),
            "reasoning" => present(&mut b, rows.reasoning()),
            "message" => match b.message.as_ref().map(|m| m.role.as_str()) {
                Some("user") => present(&mut b, rows.prompts()),
                Some("assistant") => present(&mut b, rows.replies()),
                _ => {}
            },
            _ => {}
        }
        if b.kind != "activity" || b.activity_rows.is_empty() {
            blocks.push(b);
            continue;
        }
        let begin = blocks.len();
        let mut by_row = HashMap::new();
        let mut previous = None;
        for row in b.activity_rows {
            let mode = activity_mode(rows, &row.category);
            if previous.as_ref() != Some(&row.category) {
                blocks.push(ChatBlock {
                    id: if previous.is_none() {
                        b.id.clone()
                    } else {
                        format!("activity:{}", row.id)
                    },
                    kind: "activity".into(),
                    presentation: mode as i32,
                    default_expanded: mode == Presentation::Expanded,
                    completed: b.completed,
                    ..Default::default()
                });
                previous = Some(row.category.clone());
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
    _provider: &str,
) {
    present_rows(
        blocks,
        display.rows.unwrap_or_else(crate::update::default_rows),
    );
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
                rows: None,
                working: style as i32,
                worked: style as i32,
            },
            messages,
            "claude",
        );
        blocks
    }
    #[test]
    fn recorded_reasoning_is_inline_between_collapsed_commands_for_every_provider() {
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
            rows: None,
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
            assert_eq!(rows.len(), steps.len());
            assert_eq!(rows[0].id, "activity:a");
            assert!(!rows[0].default_expanded);
            assert_eq!(rows[1].presentation(), Presentation::Direct);
            assert_eq!(rows[1].message.as_ref().unwrap().text, "step b");
            assert_eq!(rows[2].kind, "reasoning");
            assert_eq!(rows[4].id, "prose");
        }
    }

    #[test]
    fn types_control_prompts_replies_and_reasoning_independently() {
        let mut blocks: Vec<_> = ["user", "assistant", "assistant"]
            .iter()
            .map(|role| ChatBlock {
                kind: "message".into(),
                message: Some(AgentMessage {
                    role: role.to_string(),
                    kind: "text".into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect();
        blocks[2].kind = "reasoning".into();
        let mut prefs = crate::update::default_work_display();
        let rows = prefs.rows.as_mut().unwrap();
        rows.set_prompts(Presentation::Expanded);
        rows.set_reasoning(Presentation::Collapsed);
        apply_display(&mut blocks, prefs, &[], "codex");
        assert!(blocks[0].default_expanded);
        assert_eq!(blocks[1].presentation(), Presentation::Direct);
        assert_eq!(blocks[2].presentation(), Presentation::Collapsed);
    }

    #[test]
    fn searches_group_like_commands_and_accept_independent_overrides() {
        let mut search = tool("search", "completed");
        search.tool_name = "web_search".into();
        let mut other = search.clone();
        other.id = "another".into();
        other.tool_call_id = other.id.clone();
        let records = vec![search, other, tool("command", "completed")];
        for mode in [
            Presentation::Collapsed,
            Presentation::Expanded,
            Presentation::Direct,
        ] {
            let mut blocks = vec![];
            flush(
                &mut records.clone(),
                Some("search".into()),
                true,
                &mut blocks,
            );
            let mut display = crate::update::default_work_display();
            if mode != Presentation::Collapsed {
                display.rows.as_mut().unwrap().set_searches(mode);
            }
            apply_display(&mut blocks, display, &records, "codex");
            assert_eq!(blocks.len(), 2);
            assert_eq!(blocks[0].activity_rows.len(), 2);
            assert_eq!(blocks[0].presentation(), mode);
            assert_eq!(blocks[0].default_expanded, mode == Presentation::Expanded);
            assert_eq!(blocks[1].presentation(), Presentation::Collapsed);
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
                rows: None,
                worked: Style::CollapseCommands as i32,
                ..Default::default()
            };
            apply_display(&mut blocks, prefs, &records, provider);
            assert_eq!(blocks.len(), 2);
            assert!(blocks[0].default_expanded);
            assert!(!blocks[1].default_expanded);
            assert_eq!(blocks[0].activity_rows[0].output, "out-read");
            assert_eq!(blocks[1].activity_rows[0].output, "out-shell");
            assert_eq!(blocks[0].activity[1].id, "result-read");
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
