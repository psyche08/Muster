//! The model and reasoning effort of a native CLI session (ADR 0377).
//!
//! Codex lists its catalog with `model/list` and takes `model` and `effort`
//! on `turn/start` ("for this turn and subsequent turns"). Claude Code lists
//! its models in the stream-json `initialize` answer, switches with the
//! `set_model` control request, takes an effort through
//! `apply_flag_settings` (`effortLevel`) and reports both under
//! `get_settings` `applied`. A child started again after a restart is given
//! the journaled choice: `--model`/`--effort` for Claude, the next
//! `turn/start` for Codex. Shapes were read from codex-cli 0.146.0's
//! generated app-server schema and Claude Code 2.1.334's control protocol;
//! what does not fit them is skipped or refused, never guessed at.

use muster_proto::v1::{AgentChatOption, AgentChatOptions};
use serde_json::Value;

use super::Error;

/// The most models a catalog may list, and the longest name or value.
const MAX_MODELS: usize = 128;
const MAX_TEXT: usize = 256;

/// One model a session can be set to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Model {
    /// What the CLI is told: a Codex model id or a Claude alias/id.
    pub value: String,
    /// What a person sees and chooses by.
    pub name: String,
    pub detail: String,
    /// The CLI's own default, chosen when the session names none.
    pub default: bool,
    /// The canonical id a Claude alias resolves to.
    pub resolved: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= MAX_TEXT)
        .map(str::to_owned)
}

/// A value a CLI may be given on its command line or in a request.
pub(super) fn valid_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TEXT
        && !value.starts_with('-')
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn unique(mut models: Vec<Model>) -> Vec<Model> {
    models.truncate(MAX_MODELS);
    let names: Vec<String> = models.iter().map(|m| m.name.clone()).collect();
    for model in &mut models {
        if names.iter().filter(|n| **n == model.name).count() > 1 {
            model.name = format!("{} ({})", model.name, model.value);
        }
    }
    models
}

/// Codex `model/list` pages' `data`, hidden models left out.
pub(super) fn codex_models(data: &[Value]) -> Vec<Model> {
    unique(
        data.iter()
            .filter(|m| m.get("hidden").and_then(Value::as_bool) != Some(true))
            .filter_map(|m| {
                let value = text(m, "model").or_else(|| text(m, "id"))?;
                if !valid_value(&value) {
                    return None;
                }
                let efforts = m
                    .get("supportedReasoningEfforts")
                    .and_then(Value::as_array)
                    .map(|efforts| {
                        efforts
                            .iter()
                            .filter_map(|e| text(e, "reasoningEffort"))
                            .filter(|e| valid_value(e))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Model {
                    name: text(m, "displayName").unwrap_or_else(|| value.clone()),
                    detail: text(m, "description").unwrap_or_default(),
                    default: m.get("isDefault").and_then(Value::as_bool) == Some(true),
                    resolved: value.clone(),
                    default_effort: text(m, "defaultReasoningEffort").unwrap_or_default(),
                    efforts,
                    value,
                })
            })
            .collect(),
    )
}

/// Claude's `initialize` answer `models`, disabled rows left out. The
/// `default` row is the CLI's own default.
pub(super) fn claude_models(models: &[Value]) -> Vec<Model> {
    unique(
        models
            .iter()
            .filter(|m| m.get("disabled").and_then(Value::as_bool) != Some(true))
            .filter_map(|m| {
                let value = text(m, "value")?;
                if !valid_value(&value) {
                    return None;
                }
                let efforts = m
                    .get("supportedEffortLevels")
                    .and_then(Value::as_array)
                    .map(|efforts| {
                        efforts
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|e| valid_value(e))
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Model {
                    name: text(m, "displayName").unwrap_or_else(|| value.clone()),
                    detail: text(m, "description").unwrap_or_default(),
                    default: value == "default",
                    resolved: text(m, "resolvedModel").unwrap_or_else(|| value.clone()),
                    default_effort: String::new(),
                    efforts,
                    value,
                })
            })
            .collect(),
    )
}

/// The model a person chose, by the name shown or the CLI's own value.
pub(super) fn pick<'a>(models: &'a [Model], name: &str) -> Result<&'a Model, Error> {
    models
        .iter()
        .find(|m| m.name == name)
        .or_else(|| models.iter().find(|m| m.value == name))
        .ok_or_else(|| Error::Invalid("This model is not offered for the session".into()))
}

/// The effort value a person chose for `model`, by name or value.
pub(super) fn pick_effort(model: &Model, name: &str) -> Result<String, Error> {
    model
        .efforts
        .iter()
        .find(|e| effort_name(e) == name || e.as_str() == name)
        .cloned()
        .ok_or_else(|| Error::Invalid("This effort is not offered for the model".into()))
}

/// How an effort value is shown: `xhigh` reads XHigh, as in Orca and the
/// CLIs' own pickers.
pub(super) fn effort_name(value: &str) -> String {
    match value {
        "xhigh" => "XHigh".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// The model the session runs: its journaled choice, else the row the CLI
/// reports running, by value, else by the id a row resolves to (the default
/// row first). The CLI's default row stands in only when the CLI reports
/// nothing, never for a model it reports running.
pub(super) fn selected<'a>(models: &'a [Model], chosen: &str, reported: &str) -> Option<&'a Model> {
    let by = |value: &str| {
        (!value.is_empty())
            .then(|| models.iter().find(|m| m.value == value))
            .flatten()
    };
    if let Some(model) = by(chosen).or_else(|| by(reported)) {
        return Some(model);
    }
    if reported.is_empty() {
        return models.iter().find(|m| m.default);
    }
    models
        .iter()
        .find(|m| m.default && m.resolved == reported)
        .or_else(|| models.iter().find(|m| m.resolved == reported))
}

/// A model the session runs that the CLI's catalog does not list is listed
/// as it is, so the composer never names another model: the journaled
/// choice, which every turn is sent with, once the catalog has dropped it;
/// else what the CLI reports (a hidden Codex model, a Claude model set
/// outside Muster by its full id).
pub(super) fn include_running(models: &mut Vec<Model>, chosen: &str, reported: &str) {
    let (value, detail) = if valid_value(chosen) && !models.iter().any(|m| m.value == chosen) {
        (chosen, "Chosen earlier; no longer in the CLI's list")
    } else if selected(models, chosen, reported).is_none() && valid_value(reported) {
        (reported, "Running now; not in the CLI's list")
    } else {
        return;
    };
    if models.len() < MAX_MODELS {
        models.push(Model {
            value: value.into(),
            name: value.into(),
            detail: detail.into(),
            default: false,
            resolved: value.into(),
            efforts: Vec::new(),
            default_effort: String::new(),
        });
    }
}

/// Effort levels from least to most, as both CLIs name them.
const LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The effort to run after switching to `model` from `current`: kept when
/// the model offers it, or offers no choice (both CLIs keep an effort they
/// cannot apply, and the journal keeps it with them for the next model);
/// else the model's own default; else the nearest level it offers below
/// the current one, or its lowest.
pub(super) fn carried_effort(model: &Model, current: &str) -> String {
    if current.is_empty() || model.efforts.is_empty() || model.efforts.iter().any(|e| e == current)
    {
        return current.into();
    }
    if model.efforts.contains(&model.default_effort) {
        return model.default_effort.clone();
    }
    let rank = |effort: &str| LEVELS.iter().position(|level| *level == effort);
    let offered = || {
        model
            .efforts
            .iter()
            .filter_map(move |e| rank(e).map(|r| (r, e)))
    };
    rank(current)
        .and_then(|limit| {
            offered()
                .filter(|(r, _)| *r < limit)
                .max_by_key(|(r, _)| *r)
        })
        .or_else(|| offered().min_by_key(|(r, _)| *r))
        .map(|(_, e)| e.clone())
        .or_else(|| model.efforts.first().cloned())
        .unwrap_or_default()
}

/// The choices as a client lists them. `effort` is the session's effort
/// value: its journaled choice, else what the CLI reports, else the
/// model's default.
pub(super) fn shown(
    session: &str,
    models: &[Model],
    model: Option<&Model>,
    effort: &str,
) -> AgentChatOptions {
    let efforts = model.map(|m| m.efforts.as_slice()).unwrap_or_default();
    // A model that offers no effort choice is shown without one, though the
    // journal and the CLI keep the effort for the next model.
    let effort = if model.is_some() && efforts.is_empty() {
        ""
    } else if effort.is_empty() {
        model.map(|m| m.default_effort.as_str()).unwrap_or_default()
    } else {
        effort
    };
    AgentChatOptions {
        session: session.into(),
        models: models
            .iter()
            .map(|m| AgentChatOption {
                name: m.name.clone(),
                detail: m.detail.clone(),
                selected: model.is_some_and(|s| s.value == m.value),
            })
            .collect(),
        efforts: efforts
            .iter()
            .map(|e| AgentChatOption {
                name: effort_name(e),
                detail: String::new(),
                selected: e == effort,
            })
            .collect(),
        effort: if effort.is_empty() {
            String::new()
        } else {
            effort_name(effort)
        },
        model_fixed: false,
        ..if model.is_some() && efforts.is_empty() {
            let (note, note_text) = crate::display!(chat_options::CLI_NO_EFFORT).split();
            AgentChatOptions {
                note,
                note_text,
                ..Default::default()
            }
        } else {
            AgentChatOptions::default()
        }
    }
}

/// A CatBoss session's model is fixed at creation (ADR 0336).
pub(super) fn fixed(session: &str, model: &str) -> AgentChatOptions {
    AgentChatOptions {
        session: session.into(),
        models: vec![AgentChatOption {
            name: model.into(),
            detail: "CatBoss gateway".into(),
            selected: true,
        }],
        note: crate::display!(chat_options::CATBOSS_MODEL_FIXED).english,
        note_text: Some(crate::display!(chat_options::CATBOSS_MODEL_FIXED).text),
        model_fixed: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn codex() -> Vec<Model> {
        codex_models(
            json!([
                {"id":"model-a","model":"model-a","displayName":"Model A","description":"Fast",
                 "hidden":false,"isDefault":true,"defaultReasoningEffort":"low",
                 "supportedReasoningEfforts":[{"reasoningEffort":"low","description":""},
                                              {"reasoningEffort":"xhigh","description":""}]},
                {"id":"model-b","model":"model-b","displayName":"Model B","description":"",
                 "hidden":false,"isDefault":false,"defaultReasoningEffort":"medium",
                 "supportedReasoningEfforts":[{"reasoningEffort":"medium","description":""}]},
                {"id":"model-h","model":"model-h","displayName":"Hidden","description":"",
                 "hidden":true,"isDefault":false,"defaultReasoningEffort":"low",
                 "supportedReasoningEfforts":[]},
                {"id":"--evil","model":"--evil","displayName":"Evil","hidden":false}
            ])
            .as_array()
            .unwrap(),
        )
    }

    #[test]
    fn codex_catalogs_skip_hidden_and_unsafe_models() {
        let models = codex();
        assert_eq!(
            models.iter().map(|m| m.value.as_str()).collect::<Vec<_>>(),
            ["model-a", "model-b"]
        );
        assert!(models[0].default && !models[1].default);
        assert_eq!(models[0].efforts, ["low", "xhigh"]);
        assert_eq!(models[0].default_effort, "low");
    }

    #[test]
    fn claude_catalogs_keep_aliases_and_their_resolved_ids() {
        let models = claude_models(
            json!([
                {"value":"default","resolvedModel":"model-x-1","displayName":"Default (recommended)",
                 "description":"","supportedEffortLevels":["low","medium","high","xhigh","max"]},
                {"value":"sonnet","resolvedModel":"model-s-1","displayName":"Sonnet","description":"",
                 "supportedEffortLevels":["low","high"]},
                {"value":"locked","displayName":"Locked","disabled":true}
            ])
            .as_array()
            .unwrap(),
        );
        assert_eq!(models.len(), 2);
        assert!(models[0].default);
        assert_eq!(models[1].resolved, "model-s-1");
        // The journaled alias wins; with none, the model the CLI reports
        // running, even when the account default is another one.
        assert_eq!(
            selected(&models, "sonnet", "model-x-1").unwrap().value,
            "sonnet"
        );
        assert_eq!(selected(&models, "", "model-s-1").unwrap().value, "sonnet");
        assert_eq!(selected(&models, "", "model-x-1").unwrap().value, "default");
        // The default row stands in only when the CLI reports nothing.
        assert_eq!(selected(&models, "", "").unwrap().value, "default");
        assert!(selected(&models, "", "model-z-9").is_none());
    }

    /// ADR 0377: a model the CLI runs outside its list is named as it is.
    #[test]
    fn a_running_model_missing_from_the_catalog_is_listed() {
        let mut models = codex();
        include_running(&mut models, "", "model-h");
        let running = selected(&models, "", "model-h").unwrap();
        assert_eq!(
            (running.value.as_str(), running.name.as_str()),
            ("model-h", "model-h")
        );
        assert!(running.efforts.is_empty() && !running.default);
        // A listed model, an unsafe value or no report adds nothing.
        let mut listed = codex();
        include_running(&mut listed, "", "model-b");
        include_running(&mut listed, "", "--evil");
        include_running(&mut listed, "", "");
        include_running(&mut listed, "model-a", "model-b");
        include_running(&mut listed, "--evil", "model-b");
        assert_eq!(listed.len(), 2);
        // A choice the catalog dropped is what every turn still runs, so it
        // is listed and shown, not the model the CLI reported.
        let mut dropped = codex();
        include_running(&mut dropped, "model-x", "model-b");
        assert_eq!(dropped.len(), 3);
        assert_eq!(
            selected(&dropped, "model-x", "model-b").unwrap().value,
            "model-x"
        );
    }

    /// ADR 0377: a model change keeps an effort the new model offers and
    /// otherwise replaces it, so the CLI never keeps one that is not shown.
    #[test]
    fn a_model_change_carries_or_replaces_the_effort() {
        let models = codex();
        // Kept where offered; nothing to carry stays nothing.
        assert_eq!(carried_effort(&models[0], "xhigh"), "xhigh");
        assert_eq!(carried_effort(&models[1], ""), "");
        // Codex names a default for the new model.
        assert_eq!(carried_effort(&models[1], "xhigh"), "medium");
        // Claude names none: the nearest level below, else the lowest.
        let claude = |efforts: &[&str]| Model {
            value: "m".into(),
            name: "M".into(),
            detail: String::new(),
            default: false,
            resolved: "m".into(),
            efforts: efforts.iter().map(|e| e.to_string()).collect(),
            default_effort: String::new(),
        };
        assert_eq!(
            carried_effort(&claude(&["low", "medium", "high"]), "max"),
            "high"
        );
        assert_eq!(carried_effort(&claude(&["high", "max"]), "low"), "high");
        assert_eq!(carried_effort(&claude(&["fast"]), "max"), "fast");
        // A model with no effort choice keeps the effort, as both CLIs do;
        // it is shown without one.
        assert_eq!(carried_effort(&claude(&[]), "max"), "max");
        let none = claude(&[]);
        let shown = shown("s", std::slice::from_ref(&none), Some(&none), "max");
        assert!(shown.effort.is_empty() && shown.efforts.is_empty());
        assert!(!shown.note.is_empty());
    }

    #[test]
    fn choices_are_picked_by_name_or_value_and_refused_otherwise() {
        let models = codex();
        assert_eq!(pick(&models, "Model B").unwrap().value, "model-b");
        assert_eq!(pick(&models, "model-a").unwrap().value, "model-a");
        assert!(pick(&models, "Model Z").is_err());
        assert_eq!(pick_effort(&models[0], "XHigh").unwrap(), "xhigh");
        assert_eq!(pick_effort(&models[0], "low").unwrap(), "low");
        assert!(pick_effort(&models[1], "Low").is_err());
    }

    #[test]
    fn duplicate_names_are_told_apart_by_value() {
        let models = codex_models(
            json!([
                {"model":"a-1","displayName":"Same"},
                {"model":"a-2","displayName":"Same"}
            ])
            .as_array()
            .unwrap(),
        );
        assert_eq!(models[0].name, "Same (a-1)");
        assert_eq!(models[1].name, "Same (a-2)");
    }

    #[test]
    fn shown_options_mark_the_selection_and_name_efforts() {
        let models = codex();
        let model = selected(&models, "", "");
        let shown = shown("cli:k", &models, model, "");
        assert_eq!(shown.session, "cli:k");
        assert!(shown.models[0].selected && !shown.models[1].selected);
        assert_eq!(shown.effort, "Low");
        assert_eq!(
            shown
                .efforts
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["Low", "XHigh"]
        );
        assert!(!shown.model_fixed);
        let chosen = shown_for(&models, "model-b", "medium");
        assert!(chosen.models[1].selected);
        assert_eq!(chosen.effort, "Medium");
        let fixed = fixed("cli:k", "gateway-model");
        assert!(fixed.model_fixed && fixed.models[0].selected && fixed.efforts.is_empty());
    }

    fn shown_for(models: &[Model], model: &str, effort: &str) -> AgentChatOptions {
        shown("cli:k", models, selected(models, model, ""), effort)
    }
}
