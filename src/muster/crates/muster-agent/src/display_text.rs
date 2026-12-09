//! Display text that crosses a process boundary (ADR 0412 slice 3).
//!
//! The daemon runs on another device, often in another language, and has no
//! way to know the client's. So text a daemon writes for a person travels as
//! a catalog name plus arguments ([`DisplayText`]) beside the same text in
//! English, and the client renders the name in its own language with
//! [`shown`]. A client whose catalog lacks the name (an older app, a newer
//! daemon) shows the English text instead.
//!
//! ```
//! let keyed = muster_agent::display!(device_blackout::MAC_RETRYING, error = "timeout");
//! assert_eq!(keyed.english, "Blackout is not ready; retrying: timeout");
//! assert_eq!(keyed.text.key, "device_blackout.mac_retrying");
//! ```

use muster_proto::v1::DisplayText;

pub use muster_i18n::{Key, k};
use muster_i18n::Locale;

/// Text a daemon writes: the English for the plain-text field, and the
/// catalog name the client renders in its own language.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyed {
    pub english: String,
    pub text: DisplayText,
}

impl Keyed {
    /// The pair for a message's `<field>` / `<field>_text`.
    pub fn split(self) -> (String, Option<DisplayText>) {
        (self.english, Some(self.text))
    }
}

/// Builds [`Keyed`] text; [`display!`](crate::display) is the usual spelling.
pub fn keyed(key: Key, args: &[(&'static str, String)]) -> Keyed {
    let shown: Vec<(&str, &dyn std::fmt::Display)> = args
        .iter()
        .map(|(name, value)| (*name, value as &dyn std::fmt::Display))
        .collect();
    Keyed {
        english: muster_i18n::format_in(Locale::En, key, &shown),
        text: DisplayText {
            key: key.name().into(),
            args: args
                .iter()
                .map(|(name, value)| ((*name).into(), value.clone()))
                .collect(),
        },
    }
}

/// Keyed display text for another process: `display!(domain::KEY)` or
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

/// The catalog text for `text`, when this build can render it.
pub fn rendered(text: Option<&DisplayText>) -> Option<String> {
    let text = text.filter(|t| !t.key.is_empty())?;
    let args: Vec<(&str, &str)> = text
        .args
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    muster_i18n::render(&text.key, &args)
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
        let keyed = crate::display!(device_blackout::MAC_RETRYING, error = "timeout");
        let text = Some(&keyed.text);
        assert_eq!(
            muster_i18n::render_in(Locale::ZhHans, &keyed.text.key, &[("error", "timeout")]).as_deref(),
            Some("强制遮罩未就绪，正在重试：timeout")
        );
        assert_eq!(shown(text, &keyed.english), keyed.english);
        let unknown = DisplayText {
            key: "device_blackout.from_a_newer_daemon".into(),
            ..Default::default()
        };
        assert_eq!(shown(Some(&unknown), "plain"), "plain");
        assert_eq!(shown(None, "plain"), "plain");
        assert!(names(text, k::device_blackout::MAC_RETRYING));
        assert!(!names(text, k::device_blackout::MAC_OFF));
    }
}
