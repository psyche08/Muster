//! Display text that crosses a process boundary (archived ADR 0412 slice 3).
//!
//! The daemon runs on another device, often in another language, and has no
//! way to know the client's. So text a daemon writes for a person travels as
//! a catalog name plus arguments ([`DisplayText`]) beside the same text in
//! English, and the client renders the name in its own language with
//! [`shown`]. A client whose catalog lacks the name (an older app, a newer
//! daemon) shows the English text instead.
//!
//! ```
//! let text = muster_agent::display!(device_blackout::MAC_RETRYING, error = "timeout");
//! assert_eq!(text.english, "Blackout is not ready; retrying: timeout");
//! assert_eq!(text.named.unwrap().key, "device_blackout.mac_retrying");
//! ```
//!
//! Errors carry `Text` too, so an error the daemon names reaches the client
//! as catalog text (`Error.text`, `OpResult.text`) while code that reads the
//! error still sees its English:
//!
//! ```
//! use muster_agent::display_text::Text;
//! let error: Text = "Session not found".into();
//! assert_eq!(error.to_string(), "Session not found");
//! assert!(error.named.is_none());
//! ```

use muster_proto::v1::DisplayText;
use muster_proto::v1::display_text::Part;

use muster_i18n::Locale;
pub use muster_i18n::{Key, k};

/// Text a daemon writes for a person: the English for the plain-text field,
/// and the catalog name the client renders in its own language. Text no
/// catalog names (a path, another program's message) has only the English.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub english: String,
    /// Boxed: error types carry `Text`, and an error should stay small.
    pub named: Option<Box<DisplayText>>,
}

impl Text {
    /// Text the client shows as it is.
    pub fn plain(english: impl Into<String>) -> Self {
        Self {
            english: english.into(),
            named: None,
        }
    }

    /// The pair for a message's `<field>` / `<field>_text`.
    pub fn split(self) -> (String, Option<DisplayText>) {
        (self.english, self.named.map(|named| *named))
    }

    /// The catalog form for a `<field>_text`, when the text has one.
    pub fn display_text(&self) -> Option<DisplayText> {
        self.named.as_deref().cloned()
    }

    pub fn as_str(&self) -> &str {
        &self.english
    }
}

/// The English: what logs, comparisons and released clients see.
impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.english)
    }
}

/// Code that reads an error's message reads its English.
impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.english
    }
}

impl From<String> for Text {
    fn from(english: String) -> Self {
        Self::plain(english)
    }
}

impl From<&str> for Text {
    fn from(english: &str) -> Self {
        Self::plain(english)
    }
}

impl From<&String> for Text {
    fn from(english: &String) -> Self {
        Self::plain(english.as_str())
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.english
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.english == other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        &self.english == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.english == *other
    }
}

/// Builds catalog text; [`display!`](crate::display) is the usual spelling.
pub fn keyed(key: Key, args: &[(&'static str, String)]) -> Text {
    keyed_with(key, args, &[])
}

/// Catalog text with placeholders that are text themselves: catalog text is
/// rendered in the client's language, plain text goes in as it is. Nesting is
/// one level deep; text that nests text itself goes in as its English.
pub fn keyed_with(
    key: Key,
    args: &[(&'static str, String)],
    texts: &[(&'static str, Text)],
) -> Text {
    let english: Vec<(&str, &dyn std::fmt::Display)> = args
        .iter()
        .map(|(name, value)| (*name, value as &dyn std::fmt::Display))
        .chain(
            texts
                .iter()
                .map(|(name, text)| (*name, &text.english as &dyn std::fmt::Display)),
        )
        .collect();
    let mut named = DisplayText {
        key: key.name().into(),
        args: args
            .iter()
            .map(|(name, value)| ((*name).into(), value.clone()))
            .collect(),
        ..Default::default()
    };
    for (name, text) in texts {
        if let Some(inner) = text
            .named
            .as_deref()
            .filter(|inner| inner.nested.is_empty())
        {
            let part = Part {
                key: inner.key.clone(),
                args: inner.args.clone(),
            };
            named.nested.insert((*name).into(), part);
        } else {
            named.args.insert((*name).into(), text.english.clone());
        }
    }
    Text {
        english: muster_i18n::format_in(Locale::En, key, &english),
        named: Some(Box::new(named)),
    }
}

/// Catalog text for another process: `display!(domain::KEY)` or
/// `display!(domain::KEY, name = value, …)` where every `value` is `Display`.
#[macro_export]
macro_rules! display {
    ($($segment:ident)::+) => {
        $crate::display_text::keyed($crate::display_text::k::$($segment)::+, &[])
    };
    ($($segment:ident)::+, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::display_text::keyed(
            $crate::display_text::k::$($segment)::+,
            &[$((::std::stringify!($name), ::std::string::ToString::to_string(&$value))),+],
        )
    };
}

/// What a client shows for a `<field>` / `<field>_text` pair: the catalog
/// text in the client's language when this build knows the name and the
/// arguments fit, otherwise the sender's plain text.
pub fn shown(text: Option<&DisplayText>, plain: &str) -> String {
    rendered(text).unwrap_or_else(|| plain.to_string())
}

/// The catalog text for `text`, when this build can render it and all it
/// nests.
pub fn rendered(text: Option<&DisplayText>) -> Option<String> {
    let text = text.filter(|t| !t.key.is_empty())?;
    let nested: Vec<(&str, String)> = text
        .nested
        .iter()
        .map(|(name, part)| Some((name.as_str(), render(&part.key, &part.args)?)))
        .collect::<Option<_>>()?;
    let args: Vec<(&str, &str)> = text
        .args
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .chain(nested.iter().map(|(name, value)| (*name, value.as_str())))
        .collect();
    muster_i18n::render(&text.key, &args)
}

fn render(key: &str, args: &std::collections::HashMap<String, String>) -> Option<String> {
    let args: Vec<(&str, &str)> = args
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    muster_i18n::render(key, &args)
}

/// Whether `text` names `key`: how a client recognises a state the daemon
/// reports as text, in any language.
pub fn names(text: Option<&DisplayText>, key: Key) -> bool {
    text.is_some_and(|t| t.key == key.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_renders_known_names_and_falls_back_otherwise() {
        let text = crate::display!(device_blackout::MAC_RETRYING, error = "timeout");
        let named = text.named.as_deref();
        assert_eq!(
            muster_i18n::render_in(Locale::ZhHans, &named.unwrap().key, &[("error", "timeout")])
                .as_deref(),
            Some("强制遮罩未就绪，正在重试：timeout")
        );
        assert_eq!(shown(named, &text.english), text.english);
        let unknown = DisplayText {
            key: "device_blackout.from_a_newer_daemon".into(),
            ..Default::default()
        };
        assert_eq!(shown(Some(&unknown), "plain"), "plain");
        assert_eq!(shown(None, "plain"), "plain");
        assert!(names(named, k::device_blackout::MAC_RETRYING));
        assert!(!names(named, k::device_blackout::MAC_OFF));
    }

    #[test]
    fn nested_text_renders_inside_out_and_plain_text_goes_in_as_it_is() {
        let inner = crate::display!(device_blackout::MAC_RETRYING, error = "timeout");
        let outer = keyed_with(
            k::device_blackout::MAC_RETRYING,
            &[],
            &[("error", inner.clone())],
        );
        assert_eq!(
            outer.english,
            "Blackout is not ready; retrying: Blackout is not ready; retrying: timeout"
        );
        assert_eq!(
            rendered(outer.named.as_deref()),
            Some(outer.english.clone())
        );
        // Deeper nesting goes in as English.
        let deeper = keyed_with(
            k::device_blackout::MAC_RETRYING,
            &[],
            &[("error", outer.clone())],
        );
        let named = deeper.named.as_ref().unwrap();
        assert!(named.nested.is_empty());
        assert_eq!(named.args["error"], outer.english);
        let plain = keyed_with(
            k::device_blackout::MAC_RETRYING,
            &[],
            &[("error", Text::plain("/usr/bin/x"))],
        );
        assert_eq!(plain.named.as_ref().unwrap().args["error"], "/usr/bin/x");
        let mut unknown = *outer.named.unwrap();
        unknown.nested.get_mut("error").unwrap().key = "device_blackout.newer".into();
        assert_eq!(rendered(Some(&unknown)), None);
    }
}
