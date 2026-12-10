//! Presentation of successful Claude tools; no control or command execution.
use super::*;
use crate::display_text::Text;

/// Successful tool results become visible transcript cards. Calls and failures
/// remain ordinary activity. State belongs to this reader, including replay.
#[derive(Clone, Default)]
pub struct Presentation {
    calls: std::collections::HashMap<String, (String, Value)>,
    plan: Vec<(String, String)>,
    /// Claude Code's task list (`TaskCreate`, `TaskUpdate`): id, subject,
    /// status. Each change shows it as the plan.
    tasks: Vec<(String, String, String)>,
}
/// The most tasks a task list keeps.
const MAX_TASKS: usize = 100;
/// The tool a card is shown as: a task tool's card is the plan, so a later
/// plan card in the turn replaces it.
pub fn card_name(name: &str) -> &str {
    match name {
        TASK_CREATE | TASK_UPDATE => PLAN,
        other => other,
    }
}
/// A card's heading in this process's language (the app renders it), or
/// `None` for a tool that draws no card.
pub fn title(name: &str) -> Option<&'static str> {
    use muster_i18n::k::claude_cards;
    let key = match name {
        WRAP => claude_cards::NEXT_STEP,
        PLAN | TASK_CREATE | TASK_UPDATE => claude_cards::PLAN,
        START | SPAWN => claude_cards::TASK_PROPOSAL,
        DISMISS => claude_cards::TASK_WITHDRAWN,
        CHAPTER => claude_cards::CHAPTER,
        "mcp__ccd_session__hand_off_to_session" => claude_cards::HANDOFF,
        "mcp__ccd_session__list_start_targets" => claude_cards::START_TARGETS,
        "SendUserFile" => claude_cards::FILE,
        "Artifact" => claude_cards::ARTIFACT,
        _ => return None,
    };
    Some(muster_i18n::text(key))
}
fn md(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('*', "\\*")
        .replace('`', "\\`")
        .replace('<', "&lt;")
}
impl Presentation {
    pub fn plan_body(&self) -> Option<String> {
        (!self.plan.is_empty()).then(|| {
            self.plan
                .iter()
                .map(|(s, state)| {
                    format!(
                        "- {} {}",
                        match state.as_str() {
                            "completed" => "✓",
                            "in_progress" => "◉",
                            _ => "○",
                        },
                        md(s)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
    }
    /// The task list as the plan: [`Presentation::plan_body`] of its tasks.
    fn show_tasks(&mut self) -> Option<String> {
        self.plan = self
            .tasks
            .iter()
            .map(|(_, subject, status)| (subject.clone(), status.clone()))
            .collect();
        self.plan_body()
    }
    pub fn call(&mut self, id: &str, name: &str, args: &Value) {
        if !id.is_empty() && title(name).is_some() {
            self.calls.insert(id.into(), (name.into(), args.clone()));
        }
    }
    /// [`Presentation::result_text`] in English.
    pub fn result(&mut self, id: &str, result: &Value, metadata: &Value) -> Option<String> {
        self.result_text(id, result, metadata)
            .map(|body| body.english)
    }
    /// The card a successful result shows: Markdown, in which the words
    /// Muster adds itself are catalog text the client renders in its own
    /// language (ADR 0412). `None` when the result draws no card.
    pub fn result_text(&mut self, id: &str, result: &Value, metadata: &Value) -> Option<Text> {
        use muster_i18n::k::claude_cards;
        let (name, args) = self.calls.remove(id)?;
        if result["is_error"] == true {
            return None;
        }
        // The catalog form of `body`, when Muster wrote all of it.
        let mut named: Option<muster_proto::v1::DisplayText> = None;
        let mut body = match name.as_str() {
            WRAP => {
                for (_, status) in &mut self.plan {
                    *status = "completed".into();
                }
                let recap = text(&args["recap"], 1200).or_else(|| text(&args["outcome"], 1200))?;
                let ask = ["ask", "next_ask", "next_brief", "needs_user"]
                    .iter()
                    .find_map(|k| text(&args[*k], 1200));
                let mut s = recap;
                if let Some(ask) = ask {
                    s.push_str(&format!("\n\n{ask}"));
                }
                s
            }
            PLAN => {
                if let Some(items) = args["items"].as_array() {
                    let plan: Vec<_> = items
                        .iter()
                        .filter_map(|i| {
                            let status = match i["status"].as_str() {
                                Some("in_progress") => "in_progress",
                                Some("completed") => "completed",
                                _ => "pending",
                            };
                            Some((text(&i["content"], 160)?, status.into()))
                        })
                        .take(12)
                        .collect();
                    if plan.is_empty() {
                        return None;
                    }
                    self.plan = plan;
                } else {
                    for i in args["done"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                    {
                        if let Some(item) =
                            i.checked_sub(1).and_then(|i| self.plan.get_mut(i as usize))
                        {
                            item.1 = "completed".into();
                        }
                    }
                    if let Some(i) = args["start"].as_u64().and_then(|i| i.checked_sub(1)) {
                        if let Some(item) = self.plan.get_mut(i as usize) {
                            item.1 = "in_progress".into();
                        }
                    }
                    if args["advance"] == true || args["advance"] == "true" {
                        let current = self.plan.iter().position(|(_, s)| s == "in_progress");
                        if let Some(i) = current {
                            self.plan[i].1 = "completed".into();
                        }
                        let next = self
                            .plan
                            .iter()
                            .enumerate()
                            .skip(current.map_or(0, |i| i + 1))
                            .find(|(_, (_, s))| s == "pending")
                            .map(|(i, _)| i)
                            .or_else(|| self.plan.iter().position(|(_, s)| s == "pending"));
                        if let Some(i) = next {
                            self.plan[i].1 = "in_progress".into();
                        }
                    }
                }
                self.plan_body()?
            }
            TASK_CREATE => {
                let id = metadata["task"]["id"]
                    .as_str()
                    .or_else(|| metadata["taskId"].as_str())
                    .filter(|id| !id.is_empty())?;
                let subject = text(&metadata["task"]["subject"], 160)
                    .or_else(|| text(&args["subject"], 160))?;
                if !self.tasks.iter().any(|(known, ..)| known == id) && self.tasks.len() < MAX_TASKS
                {
                    self.tasks.push((id.into(), subject, "pending".into()));
                }
                self.show_tasks()?
            }
            TASK_UPDATE => {
                if metadata["success"] == false {
                    return None;
                }
                let id = args["taskId"]
                    .as_str()
                    .or_else(|| metadata["taskId"].as_str())?;
                let index = self.tasks.iter().position(|(known, ..)| known == id)?;
                match args["status"].as_str() {
                    Some("deleted") => {
                        self.tasks.remove(index);
                    }
                    Some(status @ ("pending" | "in_progress" | "completed")) => {
                        self.tasks[index].2 = status.into();
                    }
                    _ => {}
                }
                if let Some(subject) = text(&args["subject"], 160)
                    && let Some(task) = self.tasks.get_mut(index)
                    && task.0 == id
                {
                    task.1 = subject;
                }
                self.show_tasks()?
            }
            CHAPTER => format!(
                "### {}\n\n{}",
                md(&text(&args["title"], 300)?),
                text(&args["summary"], 16384).unwrap_or_default()
            ),
            "mcp__ccd_session__hand_off_to_session" => {
                let title = text(&args["title"], 300)?;
                let plan = text(&args["remaining_plan"], 16384).unwrap_or_default();
                format!("**{}**\n\n{plan}", md(&title))
            }
            "mcp__ccd_session__list_start_targets" => {
                let result = output(&result["content"]);
                if result.is_empty() {
                    let body = crate::display!(claude_cards::NO_START_TARGETS);
                    named = body.display_text();
                    body.english
                } else {
                    result.chars().take(16384).collect()
                }
            }
            START | SPAWN => {
                let title = match text(&args["title"], 300) {
                    Some(title) => Text::plain(md(&title)),
                    None => crate::display!(claude_cards::TASK),
                };
                let detail = ["tldr", "prompt", "background", "context"]
                    .iter()
                    .find_map(|k| text(&args[*k], 16384))
                    .unwrap_or_default();
                let status =
                    if args["initiation"] == "user_asked" || args["proposal_id"].is_string() {
                        crate::display!(claude_cards::PROPOSAL_STARTED)
                    } else if args["initiation"] == "offer" {
                        crate::display!(claude_cards::PROPOSAL_CHOSEN)
                    } else {
                        crate::display!(claude_cards::PROPOSAL_WAITING)
                    };
                let body = crate::display_text::keyed_with(
                    claude_cards::PROPOSAL_BODY,
                    &[("detail", detail)],
                    &[("title", title), ("status", status)],
                );
                named = body.display_text();
                body.english
            }
            DISMISS => match text(&args["reason"], 1200) {
                Some(reason) => reason,
                None => {
                    let body = crate::display!(claude_cards::PROPOSAL_WITHDRAWN);
                    named = body.display_text();
                    body.english
                }
            },
            "Artifact" => {
                let url = metadata["url"].as_str()?;
                let url = url::Url::parse(url).ok()?;
                if url.scheme() != "https"
                    || url.host_str() != Some("claude.ai")
                    || !url.path().starts_with("/code/artifact/")
                {
                    return None;
                }
                let title = metadata["title"]
                    .as_str()
                    .or_else(|| args["label"].as_str())
                    .unwrap_or("Artifact");
                format!(
                    "[{}]({})\n\n{}",
                    md(title),
                    url.as_str().replace('(', "%28").replace(')', "%29"),
                    text(&args["description"], 16384).unwrap_or_default()
                )
            }
            "SendUserFile" => {
                // Only confirmed result metadata is used to create file links.
                let caption = text(&metadata["caption"], 16384)
                    .or_else(|| text(&args["caption"], 16384))
                    .unwrap_or_default();
                let mut s = caption;
                for (i, attachment) in attachments(metadata).iter().enumerate() {
                    if let Some(path) =
                        attachment_path(attachment).filter(|_| attachment["pathValidated"] == true)
                    {
                        let label = std::path::Path::new(path).file_name()?.to_string_lossy();
                        s.push_str(&format!("\n\n[{}](muster-delivered:{id}:{i})", md(&label)));
                    }
                }
                if s.is_empty() {
                    return None;
                }
                s
            }
            _ => return None,
        };
        if body.trim().is_empty() {
            return None;
        }
        let mut end = body.len().min(32768);
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        body.truncate(end);
        Some(Text {
            english: body,
            named: named.map(Box::new),
        })
    }
}
pub(super) fn attachments(metadata: &Value) -> Vec<&Value> {
    metadata["attachments"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}
pub(super) fn attachment_path(a: &Value) -> Option<&str> {
    a["path"]
        .as_str()
        .or_else(|| a["file_path"].as_str())
        .filter(|p| std::path::Path::new(p).is_absolute())
}
