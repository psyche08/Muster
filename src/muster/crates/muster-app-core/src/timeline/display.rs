//! Apply the reader's local preferences to a bounded timeline. History,
//! receipts and the trace remain untouched. Live status is added afterwards.
use super::*;
use muster_proto::{
    app::{
        WorkDisplay,
        work_display::{Merge, Merging, Presentation, Rows, Style},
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

fn activity_merge(merge: Merging, category: &str) -> Merge {
    match category {
        "shell" => merge.commands(),
        "search" => merge.searches(),
        "read" => merge.reads(),
        _ => merge.tools(),
    }
}

fn target(block: &ChatBlock, merge: Merging, in_work: bool) -> Option<Merge> {
    let key = match block.kind.as_str() {
        "activity" => activity_merge(merge, &block.activity_rows.first()?.category),
        "reasoning" => merge.reasoning(),
        "message" => {
            let m = block.message.as_ref()?;
            if m.role != "assistant"
                || m.kind != "text"
                || !m.questions.is_empty()
                || m.phase == "final_answer"
                || (!in_work && m.phase != "commentary")
            {
                return None;
            }
            merge.updates()
        }
        _ => return None,
    };
    (!matches!(key, Merge::Separate | Merge::SameType)).then_some(key)
}

// Keep work children flat so long runs remain individually recyclable.
// CLI steps have no enclosing work block, so reuse the ordinary top-level
// disclosure. Compact previews have already been computed from the originals.
fn merge_steps(blocks: &mut Vec<ChatBlock>, display: &WorkDisplay, merge: Merging, in_work: bool) {
    use muster_proto::app::chat_block::StepGroup;
    let mut input = std::mem::take(blocks).into_iter().peekable();
    while let Some(mut first) = input.next() {
        if first.kind == "working" {
            merge_steps(&mut first.children, display, merge, true);
        }
        let Some(key) = target(&first, merge, in_work) else {
            blocks.push(first);
            continue;
        };
        let Some(group) = crate::merge_groups::active(&display.groups, key) else {
            blocks.push(first);
            continue;
        };
        let completed = first.completed;
        let matches =
            |b: &ChatBlock| b.completed == completed && target(b, merge, in_work) == Some(key);
        if !input.peek().is_some_and(matches) {
            blocks.push(first);
            continue;
        }
        let id = format!("merge:{}:{}", key as i32, first.id);
        let mut steps = vec![first];
        while let Some(next) = input.next_if(matches) {
            steps.push(next);
        }
        let title = crate::merge_groups::heading(group, &steps, completed);
        let style = if completed {
            display.worked()
        } else {
            display.working()
        };
        let expanded = style == Style::ShowAll
            || match group.presentation() {
                Presentation::Expanded => true,
                Presentation::Collapsed => false,
                _ => merge.expanded,
            };
        for (index, step) in steps.iter_mut().enumerate() {
            step.step_group = Some(StepGroup {
                id: if in_work { id.clone() } else { String::new() },
                title: if in_work && index == 0 {
                    title.clone()
                } else {
                    String::new()
                },
                expanded,
            });
            present(step, Presentation::Direct);
        }
        if in_work {
            blocks.extend(steps);
        } else {
            blocks.push(ChatBlock {
                id,
                title,
                kind: "working".into(),
                children: steps,
                completed,
                default_expanded: expanded,
                ..Default::default()
            });
        }
    }
}

// Providers have already identified their public reasoning and matched tool
// results. Split only the projection, never move a result between calls.
fn present_rows(blocks: &mut Vec<ChatBlock>, rows: Rows, merge: Merging) {
    for mut b in std::mem::take(blocks) {
        match b.kind.as_str() {
            "working" => present_rows(&mut b.children, rows, merge),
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
            if previous.as_ref() != Some(&row.category)
                || activity_merge(merge, &row.category) != Merge::SameType
            {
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
            let row = &group.activity_rows[0];
            group.title = if activity_merge(merge, &row.category) == Merge::Separate
                && !row.title.is_empty()
            {
                row.title.clone()
            } else {
                activity_summary(&group.activity).0
            };
        }
    }
}

pub(crate) fn apply_display(
    blocks: &mut Vec<ChatBlock>,
    display: WorkDisplay,
    messages: &[AgentMessage],
    _provider: &str,
) {
    let rows = display.rows.unwrap_or_else(crate::update::default_rows);
    let merge = rows.merging.unwrap_or_else(crate::update::default_merging);
    present_rows(blocks, rows, merge);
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
    if [
        merge.commands(),
        merge.searches(),
        merge.reads(),
        merge.tools(),
        merge.reasoning(),
        merge.updates(),
    ]
    .iter()
    .any(|key| !matches!(key, Merge::Separate | Merge::SameType))
    {
        merge_steps(blocks, &display, merge, false);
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
                ..Default::default()
            },
            messages,
            "claude",
        );
        blocks
    }
    fn grouping() -> WorkDisplay {
        let mut prefs = crate::update::default_work_display();
        let m = prefs.rows.as_mut().unwrap().merging.as_mut().unwrap();
        m.set_commands(Merge::GroupA);
        m.set_reasoning(Merge::GroupA);
        m.set_searches(Merge::GroupB);
        m.set_reads(Merge::GroupB);
        m.set_tools(Merge::Separate);
        prefs
    }

    #[test]
    fn adjacent_named_groups_preserve_record_ids_results_and_boundaries() {
        let thought = AgentMessage {
            id: "hint".into(),
            kind: "text".into(),
            phase: "reasoning".into(),
            role: "assistant".into(),
            text: "Inspect the current file".into(),
            ..Default::default()
        };
        let named = |id: &str, name: &str| AgentMessage {
            tool_name: name.into(),
            ..tool(id, "completed")
        };
        let result = |id: &str| AgentMessage {
            id: format!("out-{id}"),
            kind: "tool_result".into(),
            role: "tool".into(),
            text: format!("result-{id}"),
            ..tool(id, "completed")
        };
        let records = vec![
            tool("a", "completed"),
            thought,
            tool("b", "completed"),
            named("c", "web_search"),
            named("d", "read_file"),
            result("d"),
            result("c"),
            result("b"),
            named("e", "other"),
            named("f", "other"),
        ];
        for provider in ["codex", "claude", "deepseek", "codex-cli", "claude-cli"] {
            let cli = provider.ends_with("-cli");
            let mut v = for_session(&records, false, cli);
            apply_display(&mut v, grouping(), &records, provider);
            let (a, b, rest) = if cli {
                assert_eq!(v.len(), 4);
                assert!(v[0].kind == "working" && !v[0].default_expanded);
                (&v[0].children[..], &v[1].children[..], &v[2..])
            } else {
                let steps = &v[0].children;
                assert_eq!(steps.len(), 7);
                let header = steps[0].step_group.as_ref().unwrap();
                assert!(!header.title.is_empty() && !header.expanded);
                assert_eq!(header.id, steps[2].step_group.as_ref().unwrap().id);
                assert_ne!(header.id, steps[3].step_group.as_ref().unwrap().id);
                assert!(steps[1].step_group.as_ref().unwrap().title.is_empty());
                (&steps[..3], &steps[3..5], &steps[5..])
            };
            assert_eq!(a[1].message.as_ref().unwrap().id, "hint");
            assert_eq!(a[2].activity_rows[0].output, "result-b");
            assert_eq!(b[0].activity_rows[0].output, "result-c");
            assert_eq!(b[1].activity_rows[0].output, "result-d");
            assert_eq!(rest.len(), 2);
            assert!(
                rest.iter()
                    .all(|r| r.step_group.is_none() && r.activity_rows.len() == 1)
            );
        }
    }

    #[test]
    fn edited_groups_use_actual_counts_and_hold_their_id_when_renamed() {
        let records = [tool("a", "completed"), tool("b", "completed")];
        for cli in [false, true] {
            let mut prefs = grouping();
            let render = |prefs: &WorkDisplay| {
                let mut blocks = for_session(&records, false, cli);
                apply_display(
                    &mut blocks,
                    prefs.clone(),
                    &records,
                    if cli { "codex-cli" } else { "codex" },
                );
                let header = &blocks[0];
                if cli {
                    (
                        header.id.clone(),
                        header.title.clone(),
                        header.default_expanded,
                    )
                } else {
                    let group = header.children[0].step_group.as_ref().unwrap();
                    (group.id.clone(), group.title.clone(), group.expanded)
                }
            };
            let before = render(&prefs);
            prefs.groups[0].name = "Build".into();
            prefs.groups[0].heading = "{if commands}{name} × {commands}{else}Other{end}".into();
            prefs.groups[0].set_presentation(Presentation::Expanded);
            let after = render(&prefs);
            assert_eq!(after, (before.0, "Build × 2".to_string(), true));
            prefs
                .rows
                .as_mut()
                .unwrap()
                .merging
                .as_mut()
                .unwrap()
                .expanded = true;
            prefs.groups[0].set_presentation(Presentation::Collapsed);
            assert!(!render(&prefs).2);
            prefs.set_working(Style::ShowAll);
            prefs.set_worked(Style::ShowAll);
            assert!(render(&prefs).2);
        }
    }

    #[test]
    fn merging_updates_never_swallows_answers_questions_or_phase_changes() {
        let update = |id: &str, phase: &str| ChatBlock {
            id: id.into(),
            kind: "message".into(),
            message: Some(AgentMessage {
                id: id.into(),
                kind: "text".into(),
                role: "assistant".into(),
                text: id.into(),
                phase: phase.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut prefs = grouping();
        let m = prefs.rows.as_mut().unwrap().merging.as_mut().unwrap();
        m.set_updates(Merge::GroupC);
        m.expanded = true;
        let mut question = update("question", "commentary");
        question
            .message
            .as_mut()
            .unwrap()
            .questions
            .push(Default::default());
        let mut v = vec![
            update("a", "commentary"),
            update("b", "commentary"),
            question,
            update("c", "commentary"),
            update("final", "final_answer"),
            update("d", "commentary"),
            ChatBlock {
                completed: true,
                ..update("e", "commentary")
            },
        ];
        apply_display(&mut v, prefs, &[], "codex-cli");
        assert_eq!(v.len(), 6);
        assert_eq!(v[0].children.len(), 2);
        assert!(v[0].default_expanded);
        assert_eq!(v[1].id, "question");
        assert_eq!(v[3].id, "final");
        assert!(v[1..].iter().all(|b| b.kind == "message"));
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
            ..Default::default()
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
            apply_display(&mut v, prefs.clone(), &[], provider);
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
