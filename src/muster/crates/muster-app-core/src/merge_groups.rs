//! Local display templates. Only aggregate counters and localized type labels
//! enter this interpreter. Text substitutions are never parsed as syntax.
use muster_i18n::{k, t, text};
use muster_proto::app::{
    ChatBlock, GroupPreview, WorkDisplay,
    work_display::{Group, Merge, Merging, Presentation},
};

use Merge::{GroupA, GroupB, GroupC, GroupD, GroupE, GroupF};
const SLOTS: [(Merge, &str); 6] = [
    (GroupA, "A"),
    (GroupB, "B"),
    (GroupC, "C"),
    (GroupD, "D"),
    (GroupE, "E"),
    (GroupF, "F"),
];

pub fn defaults() -> Vec<Group> {
    SLOTS
        .iter()
        .map(|&(id, _)| Group {
            id: id as i32,
            inactive: matches!(id, GroupD | GroupE | GroupF),
            ..Default::default()
        })
        .collect()
}

fn default_name(id: Merge) -> String {
    let letter = SLOTS.iter().find(|s| s.0 == id).map_or("", |s| s.1);
    t!(timeline::MERGE_NAME, letter = letter)
}

fn name(group: &Group) -> String {
    if group.name.is_empty() {
        default_name(group.id())
    } else {
        group.name.clone()
    }
}

pub fn project(display: &WorkDisplay) -> WorkDisplay {
    let mut view = display.clone();
    for group in &mut view.groups {
        group.default_name = default_name(group.id());
    }
    view
}

pub fn active(groups: &[Group], id: Merge) -> Option<&Group> {
    groups.iter().find(|g| !g.inactive && g.id() == id)
}

fn assignments(m: &mut Merging) -> [&mut i32; 6] {
    [
        &mut m.reasoning,
        &mut m.updates,
        &mut m.commands,
        &mut m.searches,
        &mut m.reads,
        &mut m.tools,
    ]
}

// The original three group IDs remain valid for readers upgrading without
// a saved list. Never reassign a removed group's members to a later reuse.
pub fn restore(display: &mut WorkDisplay) {
    let mut slots = defaults();
    for item in std::mem::take(&mut display.groups) {
        if let Some(slot) = slots.iter_mut().find(|g| g.id == item.id) {
            if item.inactive {
                slot.inactive = true;
            } else if let Ok((group, _)) = checked(item) {
                *slot = group;
            }
        }
    }
    display.groups = slots;
    if let Some(m) = display.rows.as_mut().and_then(|r| r.merging.as_mut()) {
        for field in assignments(m) {
            if display.groups.iter().any(|g| g.id == *field && g.inactive) {
                *field = Merge::Separate as i32;
            }
        }
    }
}

pub fn valid_targets(groups: &[Group], mut m: Merging) -> bool {
    assignments(&mut m).into_iter().all(|field| {
        matches!(
            Merge::try_from(*field),
            Ok(Merge::Separate | Merge::SameType)
        ) || groups.iter().any(|g| g.id == *field && !g.inactive)
    })
}

fn checked(mut g: Group) -> Result<(Group, String), &'static str> {
    g.default_name.clear();
    if !SLOTS.iter().any(|s| s.0 == g.id())
        || !matches!(
            Presentation::try_from(g.presentation),
            Ok(Presentation::Unspecified | Presentation::Expanded | Presentation::Collapsed)
        )
        || g.name.chars().count() > 48
        || g.name.chars().any(char::is_control)
    {
        return Err(text(k::timeline::MERGE_BAD_NAME));
    }
    g.name = g.name.trim().to_owned();
    if g.heading.chars().count() > 512 || g.heading.chars().any(char::is_control) {
        return Err(text(k::timeline::MERGE_BAD_LENGTH));
    }
    g.heading = g.heading.trim().to_owned();
    let sample = format_heading(&g, &[1, 0, 2, 1, 0, 0], true)?;
    Ok((g, sample))
}

pub fn edit(display: &mut WorkDisplay, draft: Group) -> GroupPreview {
    let mut preview = GroupPreview {
        draft: Some(draft.clone()),
        ..Default::default()
    };
    let Some(index) = display.groups.iter().position(|g| g.id == draft.id) else {
        preview.error = text(k::timeline::MERGE_BAD_NAME).into();
        return preview;
    };
    if draft.inactive {
        display.groups[index] = Group {
            id: draft.id,
            inactive: true,
            ..Default::default()
        };
        if let Some(m) = display.rows.as_mut().and_then(|r| r.merging.as_mut()) {
            for field in assignments(m) {
                if *field == draft.id {
                    *field = Merge::Separate as i32;
                }
            }
        }
        return preview;
    }
    match checked(draft) {
        Err(reason) => preview.error = reason.into(),
        Ok((g, sample)) => {
            let label = name(&g).to_lowercase();
            if display.groups.iter().any(|other| {
                other.id != g.id && !other.inactive && name(other).to_lowercase() == label
            }) {
                preview.error = text(k::timeline::MERGE_BAD_NAME).into();
            } else {
                preview.example = sample;
                display.groups[index] = g;
            }
        }
    }
    preview
}

const TYPES: [&str; 6] = [
    "reasoning",
    "updates",
    "commands",
    "searches",
    "reads",
    "tools",
];
type Counts = [usize; 6];

pub fn heading(group: &Group, steps: &[ChatBlock], completed: bool) -> String {
    let mut counts = [0; 6];
    for step in steps {
        let index = match step.kind.as_str() {
            "reasoning" => 0,
            "message" => 1,
            _ => match step.activity_rows.first().map(|r| r.category.as_str()) {
                Some("shell") => 2,
                Some("search") => 3,
                Some("read") => 4,
                _ => 5,
            },
        };
        counts[index] += 1;
    }
    format_heading(group, &counts, completed).unwrap_or_else(|_| name(group))
}

fn number(var: &str, counts: &Counts, completed: bool) -> Result<usize, &'static str> {
    match var {
        "count" => Ok(counts.iter().sum()),
        "completed" => Ok(usize::from(completed)),
        _ => TYPES
            .iter()
            .position(|v| *v == var)
            .map(|i| counts[i])
            .ok_or_else(|| text(k::timeline::MERGE_BAD_VARIABLE)),
    }
}

fn condition(expr: &str, counts: &Counts, completed: bool) -> Result<bool, &'static str> {
    let bad = text(k::timeline::MERGE_BAD_CONDITION);
    let split = expr.find(['=', '!', '<', '>']).unwrap_or(expr.len());
    let (var, rest) = expr.split_at(split);
    let n = number(var.trim(), counts, completed)?;
    if rest.is_empty() {
        return Ok(n != 0);
    }
    let split = rest
        .find(|c: char| !matches!(c, '=' | '!' | '<' | '>'))
        .ok_or(bad)?;
    let (op, value) = rest.split_at(split);
    let value = value.trim().parse::<usize>().map_err(|_| bad)?;
    match op {
        "==" => Ok(n == value),
        "!=" => Ok(n != value),
        ">" => Ok(n > value),
        ">=" => Ok(n >= value),
        "<" => Ok(n < value),
        "<=" => Ok(n <= value),
        _ => Err(bad),
    }
}

fn format_heading(g: &Group, counts: &Counts, completed: bool) -> Result<String, &'static str> {
    let label = name(g);
    let mut input = g.heading.as_str();
    if input.is_empty() {
        let count: usize = counts.iter().sum();
        return Ok(t!(timeline::MERGED_STEPS, group = label, count = count));
    }
    let mut out = String::new();
    let mut visible = true;
    // Each frame tracks parent visibility, the condition, and whether else was seen.
    let mut stack = Vec::new();
    let bad = text(k::timeline::MERGE_BAD_CONDITION);
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("{{") {
            if visible {
                out.push('{');
            }
            input = rest;
        } else if let Some(rest) = input.strip_prefix("}}") {
            if visible {
                out.push('}');
            }
            input = rest;
        } else if let Some(rest) = input.strip_prefix('{') {
            let (tag, rest) = rest
                .split_once('}')
                .ok_or_else(|| text(k::timeline::MERGE_BAD_BRACE))?;
            input = rest;
            let tag = tag.trim();
            if let Some(expr) = tag.strip_prefix("if ") {
                if stack.len() >= 8 {
                    return Err(text(k::timeline::MERGE_BAD_LENGTH));
                }
                let test = condition(expr, counts, completed)?;
                stack.push((visible, test, false));
                visible &= test;
            } else if tag == "else" {
                let (parent, test, seen) = stack.last_mut().ok_or(bad)?;
                if *seen {
                    return Err(bad);
                }
                *seen = true;
                visible = *parent && !*test;
            } else if tag == "end" {
                visible = stack.pop().ok_or(bad)?.0;
            } else if tag == "name" {
                if visible {
                    out.push_str(&label);
                }
            } else if tag == "types" {
                if visible {
                    let labels = [
                        k::timeline::REASONING,
                        k::timeline::MERGE_UPDATES,
                        k::timeline::MERGE_COMMANDS,
                        k::timeline::MERGE_SEARCHES,
                        k::timeline::MERGE_READS,
                        k::timeline::MERGE_TOOLS,
                    ];
                    let names = labels
                        .into_iter()
                        .zip(counts)
                        .filter(|(_, n)| **n > 0)
                        .map(|(k, _)| text(k))
                        .collect::<Vec<_>>();
                    out.push_str(&names.join(" · "));
                }
            } else {
                // Validate both branches even when the preview skips one.
                let n = number(tag, counts, completed)?;
                if visible {
                    out.push_str(&n.to_string());
                }
            }
        } else {
            let len = input.find(['{', '}']).unwrap_or(input.len());
            if len == 0 {
                return Err(text(k::timeline::MERGE_BAD_BRACE));
            }
            if visible {
                out.push_str(&input[..len]);
            }
            input = &input[len..];
        }
    }
    if !stack.is_empty() {
        return Err(bad);
    }
    if out.trim().is_empty() {
        return Ok(label);
    }
    Ok(out.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(heading: &str) -> Group {
        Group {
            id: GroupA as i32,
            name: "检查 {count}".into(),
            heading: heading.into(),
            ..Default::default()
        }
    }

    #[test]
    fn literals_counts_and_conditions_use_only_the_current_run() {
        let run = [1, 0, 2, 1, 0, 0];
        let show = |source: &str| format_heading(&group(source), &run, true).unwrap();
        assert_eq!(show("基础检查"), "基础检查");
        assert_eq!(show("{name} · {{ok}}"), "检查 {count} · {ok}");
        assert_eq!(
            show("{count}/{reasoning}/{updates}/{commands}/{searches}/{reads}/{tools}"),
            "4/1/0/2/1/0/0"
        );
        assert_eq!(
            show("{types}"),
            [
                k::timeline::REASONING,
                k::timeline::MERGE_COMMANDS,
                k::timeline::MERGE_SEARCHES
            ]
            .map(text)
            .join(" · ")
        );
        let f =
            group("{if completed}{if commands >= 2}{commands} 次{else}少量{end}{else}工作中{end}");
        assert_eq!(format_heading(&f, &run, true).unwrap(), "2 次");
        assert_eq!(
            format_heading(&f, &[1, 1, 1, 0, 0, 0], true).unwrap(),
            "少量"
        );
        assert_eq!(format_heading(&f, &run, false).unwrap(), "工作中");
        assert_eq!(show("{if reads}no{else}{if count==4}yes{end}{end}"), "yes");
        assert_eq!(show("{if tools}unused{end}"), "检查 {count}");
        for op in ["!=1", ">1", ">=2", "<3", "<=2", "==2"] {
            assert_eq!(show(&format!("{{if commands{op}}}ok{{end}}")), "ok");
        }
    }

    #[test]
    fn invalid_format_in_either_branch_never_replaces_a_valid_heading() {
        let mut display = crate::update::default_work_display();
        let saved = display.clone();
        for source in [
            "{if commands}ok{else}{unknown}{end}",
            "{if reads}{else}{else}{end}",
            "{end}",
            "{else}",
            "{if types}x{end}",
            "{if count=1}x{end}",
            "{count",
            "unmatched}",
            "{if commands}x",
            "{if reads >}x{end}",
            "{if commands > one}x{end}",
            "bad\nline",
            &"a".repeat(513),
            &format!("{}x{}", "{if count}".repeat(9), "{end}".repeat(9)),
        ] {
            assert!(
                !edit(&mut display, group(source)).error.is_empty(),
                "{source}"
            );
            assert_eq!(display, saved);
        }
        assert!(
            edit(&mut display, group(&"中".repeat(512)))
                .error
                .is_empty()
        );
        let mut duplicate = group("test");
        duplicate.id = GroupB as i32;
        assert!(!edit(&mut display, duplicate).error.is_empty());
    }
}
