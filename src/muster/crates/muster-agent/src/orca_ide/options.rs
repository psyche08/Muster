//! The model and effort choices of an Orca chat, read from the answer to
//! `agentSession.options`.
//!
//! The answer's shape comes from Orca 1.4.278's installed code and is not
//! confirmed on a running instance (ADR 0340, "To confirm on a running
//! instance"): what does not fit it is refused, never guessed at. The keys
//! a choice is set under ([`MODEL`], [`EFFORT`]) are unconfirmed too; Orca
//! refuses a key it does not know before it changes anything.

use muster_proto::v1::{AgentChatOption, AgentChatOptions};
use serde_json::Value;

use crate::Error;

/// The option keys `agentSession.setOption` is given.
pub const MODEL: &str = "model";
pub const EFFORT: &str = "effort";

/// The most models or efforts an answer may list.
const MAX_CHOICES: usize = 256;
const MAX_NAME: usize = 512;

/// One choice: the value Orca is told and the name a person sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub choice: Choice,
    pub default: bool,
    pub efforts: Vec<Choice>,
}

/// What a chat can be set to, and what it is set to now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    pub models: Vec<Model>,
    /// The value of the current model, when Orca names one.
    model: Option<String>,
    /// The value of the current effort, when Orca names one.
    effort: Option<String>,
}

fn unread() -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::ORCA_MODEL_CHOICES_HAVE_SHAPE_BUILD
    ))
}

fn bounded(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|text| !text.is_empty() && text.len() <= MAX_NAME)
}

/// A choice written as a bare value, or as an object with an `id` (or
/// `value`) and an optional `label`.
fn choice(value: &Value) -> Option<Choice> {
    if let Some(text) = bounded(value) {
        return Some(Choice {
            value: text.to_owned(),
            name: text.to_owned(),
        });
    }
    let id = bounded(&value["id"]).or_else(|| bounded(&value["value"]))?;
    Some(Choice {
        value: id.to_owned(),
        name: bounded(&value["label"]).unwrap_or(id).to_owned(),
    })
}

/// Names a person chooses by must tell the choices apart: a name two
/// choices share is replaced by each one's value. Choices that share a
/// value, or still share a name after that, are an answer not read:
/// none is picked by its place in the list.
fn distinct<'a>(choices: impl Iterator<Item = &'a mut Choice>) -> Result<(), Error> {
    let mut choices: Vec<_> = choices.collect();
    let twice = |texts: &[String]| {
        texts
            .iter()
            .enumerate()
            .any(|(at, text)| texts[..at].contains(text))
    };
    let values: Vec<String> = choices.iter().map(|choice| choice.value.clone()).collect();
    if twice(&values) {
        return Err(unread());
    }
    let names: Vec<String> = choices.iter().map(|choice| choice.name.clone()).collect();
    for choice in &mut choices {
        if names.iter().filter(|name| **name == choice.name).count() > 1 {
            choice.name = choice.value.clone();
        }
    }
    let names: Vec<String> = choices.iter().map(|choice| choice.name.clone()).collect();
    if twice(&names) {
        return Err(unread());
    }
    Ok(())
}

/// Reads the answer to `agentSession.options`, bare or wrapped as a
/// session mutation's is.
pub fn parse(result: &Value) -> Result<Choices, Error> {
    let result = if result["ok"] == true && result["value"].is_object() {
        &result["value"]
    } else {
        result
    };
    let listed = result["models"]
        .as_array()
        .filter(|models| !models.is_empty() && models.len() <= MAX_CHOICES)
        .ok_or_else(unread)?;
    let mut models = Vec::new();
    for entry in listed {
        if !entry.is_object() {
            return Err(unread());
        }
        let mut efforts = Vec::new();
        match &entry["efforts"] {
            Value::Null => {}
            Value::Array(values) if values.len() <= MAX_CHOICES => {
                for value in values {
                    efforts.push(choice(value).ok_or_else(unread)?);
                }
            }
            _ => return Err(unread()),
        }
        distinct(efforts.iter_mut())?;
        models.push(Model {
            choice: choice(entry).ok_or_else(unread)?,
            default: entry["isDefault"] == true,
            efforts,
        });
    }
    distinct(models.iter_mut().map(|model| &mut model.choice))?;
    let current = |key: &str| bounded(&result["current"][key]).map(str::to_owned);
    Ok(Choices {
        models,
        model: current(MODEL),
        effort: current(EFFORT),
    })
}

impl Choices {
    /// The model the chat runs under: the one Orca names, else its default.
    pub fn selected(&self) -> Option<&Model> {
        match &self.model {
            Some(current) => self.models.iter().find(|m| m.choice.value == *current),
            None => self.models.iter().find(|model| model.default),
        }
    }

    /// The value of the model a person chose by name.
    pub fn model(&self, name: &str) -> Result<&str, Error> {
        self.models
            .iter()
            .find(|model| model.choice.name == name)
            .map(|model| model.choice.value.as_str())
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::MODEL_NOT_OFFERED)))
    }

    /// The value of the effort a person chose by name, among the efforts
    /// of the current model.
    pub fn effort(&self, name: &str) -> Result<&str, Error> {
        self.selected()
            .and_then(|model| model.efforts.iter().find(|effort| effort.name == name))
            .map(|effort| effort.value.as_str())
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::EFFORT_NOT_OFFERED_MODEL)))
    }

    /// The choices as a client lists them.
    pub fn shown(&self, session: &str) -> AgentChatOptions {
        let selected = self.selected();
        let efforts = selected
            .map(|model| model.efforts.as_slice())
            .unwrap_or_default();
        let effort = efforts
            .iter()
            .find(|effort| Some(&effort.value) == self.effort.as_ref());
        AgentChatOptions {
            session: session.into(),
            models: self
                .models
                .iter()
                .map(|model| AgentChatOption {
                    name: model.choice.name.clone(),
                    detail: String::new(),
                    selected: selected.is_some_and(|s| s.choice.value == model.choice.value),
                })
                .collect(),
            efforts: efforts
                .iter()
                .map(|choice| AgentChatOption {
                    name: choice.name.clone(),
                    detail: String::new(),
                    selected: effort.is_some_and(|e| e.value == choice.value),
                })
                .collect(),
            effort: effort.map(|e| e.name.clone()).unwrap_or_default(),
            model_fixed: false,
            ..if efforts.is_empty() {
                let (note, note_text) = crate::display!(chat_options::ORCA_NO_EFFORT).split();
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer() -> Value {
        json!({"current": {"model": "model-b", "effort": "high"},
            "models": [
                {"id": "model-a", "label": "Model A", "isDefault": true, "efforts": []},
                {"id": "model-b", "label": "Model B",
                 "efforts": ["low", {"id": "high", "label": "High"}]}],
            "sessionNeverStarted": false})
    }

    #[test]
    fn the_choices_name_what_is_selected() {
        for result in [answer(), json!({"ok": true, "value": answer()})] {
            let shown = parse(&result).unwrap().shown("s-1");
            assert_eq!(shown.session, "s-1");
            let models: Vec<_> = shown
                .models
                .iter()
                .map(|m| (&*m.name, m.selected))
                .collect();
            assert_eq!(models, [("Model A", false), ("Model B", true)]);
            let efforts: Vec<_> = shown
                .efforts
                .iter()
                .map(|e| (&*e.name, e.selected))
                .collect();
            assert_eq!(efforts, [("low", false), ("High", true)]);
            assert_eq!(shown.effort, "High");
            assert!(shown.note.is_empty());
        }
    }

    #[test]
    fn without_a_current_model_the_default_is_the_selected_one() {
        let mut result = answer();
        result["current"] = json!({});
        let choices = parse(&result).unwrap();
        assert_eq!(choices.selected().unwrap().choice.value, "model-a");
        let shown = choices.shown("s-1");
        assert!(shown.efforts.is_empty());
        assert!(shown.effort.is_empty());
        assert!(!shown.note.is_empty());
    }

    #[test]
    fn a_choice_is_set_by_the_value_behind_its_name() {
        let choices = parse(&answer()).unwrap();
        assert_eq!(choices.model("Model A").unwrap(), "model-a");
        assert_eq!(choices.effort("High").unwrap(), "high");
        // A value is not a name, and an effort of another model is not
        // offered.
        assert!(matches!(choices.model("model-a"), Err(Error::Invalid(_))));
        assert!(matches!(choices.effort("max"), Err(Error::Invalid(_))));
    }

    #[test]
    fn names_two_choices_share_give_way_to_their_values() {
        let result = json!({"models": [
            {"id": "model-a", "label": "Same"}, {"id": "model-b", "label": "Same"},
            {"id": "model-c", "label": "Other"}]});
        let choices = parse(&result).unwrap();
        let names: Vec<_> = choices.models.iter().map(|m| &*m.choice.name).collect();
        assert_eq!(names, ["model-a", "model-b", "Other"]);
    }

    #[test]
    fn an_answer_of_another_shape_is_not_read() {
        for result in [
            json!({}),
            json!({"models": []}),
            json!({"models": "model-a"}),
            json!({"models": [1]}),
            json!({"models": [{"label": "No id"}]}),
            json!({"models": [{"id": ""}]}),
            json!({"models": [{"id": "model-a", "efforts": "high"}]}),
            json!({"models": [{"id": "model-a", "efforts": [{}]}]}),
            json!({"ok": false, "refusal": {"code": "forbidden"}}),
            // Two choices with one id.
            json!({"models": [{"id": "model-a"}, {"id": "model-a", "label": "Other"}]}),
            json!({"models": [{"id": "model-a", "efforts": ["low", {"id": "low", "label": "Low"}]}]}),
            // A shared name gives way to an id that is another's name.
            json!({"models": [{"id": "a", "label": "Same"}, {"id": "b", "label": "Same"},
                {"id": "c", "label": "a"}]}),
        ] {
            assert!(
                matches!(parse(&result), Err(Error::Unavailable(_))),
                "{result}"
            );
        }
    }
}
