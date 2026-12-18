//! muster-i18n (ADR 0018): the display strings Rust produces for people,
//! in English and Simplified Chinese.
//!
//! Every user-visible string a Rust ViewModel carries comes from the keyed
//! catalog in `catalog/*.toml`, compiled by `build.rs` into the constants of
//! [`k`]. The platform shell chooses the locale (the system language, or the
//! override in Settings) and passes it through the ABI: `locale` in the
//! `muster_core_new` configuration, then `Intent.set_locale` when the person
//! changes it. One process shows one language, so the locale is process-wide.
//!
//! ```
//! use muster_i18n::{Locale, t};
//! muster_i18n::set_locale(Locale::ZhHans);
//! assert_eq!(t!(common::RETRY), "重试");
//! assert_eq!(t!(common::FAILED_WITH, error = "timeout"), "失败：timeout");
//! # muster_i18n::set_locale(Locale::En);
//! ```
//!
//! Text that must match another application's UI or a protocol (AX labels,
//! status words read from a desktop app, wire literals) and log text are not
//! display strings and stay out of the catalog.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

/// One catalog entry. The constants in [`k`] are the only values.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key(u16);

impl Key {
    /// The entry's dotted name, `<domain>.<key>`: what diagnostics print and
    /// what another process sends to name the entry (archived ADR 0412 slice 3).
    pub fn name(self) -> &'static str {
        NAMES[self.0 as usize]
    }

    /// The entry a dotted name names, or `None` when this build's catalog
    /// does not have it (a newer daemon's key, say).
    pub fn from_name(name: &str) -> Option<Key> {
        static INDEX: OnceLock<HashMap<&'static str, Key>> = OnceLock::new();
        INDEX
            .get_or_init(|| {
                NAMES
                    .iter()
                    .enumerate()
                    .map(|(i, name)| (*name, Key(i as u16)))
                    .collect()
            })
            .get(name)
            .copied()
    }
}

/// The languages the catalog carries. English is the fallback for every
/// language the catalog does not have.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Locale {
    #[default]
    En,
    ZhHans,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::En, Locale::ZhHans];

    /// The BCP 47 tag the shells and native catalogs use.
    pub fn tag(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhHans => "zh-Hans",
        }
    }

    /// The catalog locale for a BCP 47 tag or a POSIX locale name: any
    /// Chinese tag (`zh`, `zh-Hans`, `zh-CN`, `zh_CN`, `zh-Hans-CN`) is
    /// Simplified Chinese, everything else English. Shells pass the language
    /// their native catalog resolved, so the two always agree.
    pub fn from_tag(tag: &str) -> Locale {
        let tag = tag.trim().to_ascii_lowercase();
        let language = tag.split(['-', '_', '.', '@']).next().unwrap_or("");
        match language {
            "zh" => Locale::ZhHans,
            _ => Locale::En,
        }
    }

    fn from_u8(value: u8) -> Locale {
        match value {
            1 => Locale::ZhHans,
            _ => Locale::En,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Locale::En => 0,
            Locale::ZhHans => 1,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Sets the process's display locale. Text rendered afterwards uses it;
/// text already rendered keeps its language until it is rendered again.
pub fn set_locale(locale: Locale) {
    CURRENT.store(locale.to_u8(), Ordering::Relaxed);
}

/// The process's display locale (English until a shell sets one).
pub fn locale() -> Locale {
    Locale::from_u8(CURRENT.load(Ordering::Relaxed))
}

/// The entry's text in the current locale, placeholders unfilled.
pub fn text(key: Key) -> &'static str {
    text_in(locale(), key)
}

/// The entry's text in `locale`, placeholders unfilled.
pub fn text_in(locale: Locale, key: Key) -> &'static str {
    let index = key.0 as usize;
    match locale {
        Locale::En => EN[index],
        Locale::ZhHans => ZH_HANS[index],
    }
}

/// The entry in the current locale with `{name}` placeholders filled.
pub fn format(key: Key, args: &[(&str, &dyn Display)]) -> String {
    format_in(locale(), key, args)
}

/// The entry in `locale` with `{name}` placeholders filled. `{{` and `}}`
/// are literal braces. A placeholder without an argument stays as written;
/// debug builds assert that the arguments and placeholders match.
pub fn format_in(locale: Locale, key: Key, args: &[(&str, &dyn Display)]) -> String {
    let template = text_in(locale, key);
    let mut out = String::with_capacity(template.len() + 16);
    let mut used = vec![false; args.len()];
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if let (true, Some(end)) = (tail.starts_with('{'), tail.find('}')) {
            let name = &tail[1..end];
            match args.iter().position(|(arg, _)| *arg == name) {
                Some(found) => {
                    used[found] = true;
                    out.push_str(&args[found].1.to_string());
                }
                None => {
                    debug_assert!(false, "{}: no argument for {{{name}}}", key.name());
                    out.push_str(&tail[..=end]);
                }
            }
            rest = &tail[end + 1..];
        } else {
            // build.rs rejects stray braces; keep any as written.
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    debug_assert!(
        used.iter().all(|u| *u),
        "{}: an argument has no placeholder",
        key.name()
    );
    out
}

/// The `{name}` placeholders of an entry's text, in order.
fn placeholders(template: &str) -> impl Iterator<Item = &str> {
    let mut rest = template;
    std::iter::from_fn(move || {
        loop {
            let i = rest.find(['{', '}'])?;
            let tail = &rest[i..];
            if tail.starts_with("{{") || tail.starts_with("}}") {
                rest = &tail[2..];
                continue;
            }
            if let (true, Some(end)) = (tail.starts_with('{'), tail.find('}')) {
                rest = &tail[end + 1..];
                return Some(&tail[1..end]);
            }
            rest = &tail[1..];
        }
    })
}

/// Text another process sent as a catalog name and arguments (ADR 0018
/// slice 3), in the current locale. `None` when this build's catalog lacks
/// the name or the arguments do not fill the entry's placeholders exactly,
/// so the caller shows the sender's own text instead; never panics on what
/// a peer sends.
pub fn render(name: &str, args: &[(&str, &str)]) -> Option<String> {
    render_in(locale(), name, args)
}

/// [`render`] in `locale`.
pub fn render_in(locale: Locale, name: &str, args: &[(&str, &str)]) -> Option<String> {
    let key = Key::from_name(name)?;
    let template = text_in(locale, key);
    let wanted: Vec<&str> = placeholders(template).collect();
    let fits = wanted
        .iter()
        .all(|w| args.iter().any(|(name, _)| name == w))
        && args.iter().all(|(name, _)| wanted.contains(name));
    if !fits {
        return None;
    }
    let args: Vec<(&str, &dyn Display)> = args
        .iter()
        .map(|(name, value)| (*name, value as &dyn Display))
        .collect();
    Some(format_in(locale, key, &args))
}

/// A catalog entry as a `String` in the current locale:
/// `t!(domain::KEY)` or `t!(domain::KEY, name = value, …)` where every
/// `value` is `Display`.
#[macro_export]
macro_rules! t {
    ($($segment:ident)::+) => {
        ::std::string::String::from($crate::text($crate::k::$($segment)::+))
    };
    ($($segment:ident)::+, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::format(
            $crate::k::$($segment)::+,
            &[$((::std::stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_map_to_catalog_locales() {
        for tag in [
            "zh",
            "zh-Hans",
            "zh-CN",
            "zh_CN",
            "zh-Hans-CN",
            "ZH-hans",
            "zh_CN.UTF-8",
        ] {
            assert_eq!(Locale::from_tag(tag), Locale::ZhHans, "{tag}");
        }
        for tag in ["en", "en-US", "en_GB", "fr-FR", "", "C", "zhx"] {
            assert_eq!(Locale::from_tag(tag), Locale::En, "{tag}");
        }
        for locale in Locale::ALL {
            assert_eq!(Locale::from_tag(locale.tag()), locale);
        }
    }

    #[test]
    fn every_entry_has_both_locales() {
        assert_eq!(EN.len(), NAMES.len());
        assert_eq!(ZH_HANS.len(), NAMES.len());
        for i in 0..NAMES.len() {
            assert!(!EN[i].is_empty() && !ZH_HANS[i].is_empty(), "{}", NAMES[i]);
        }
    }

    #[test]
    fn formats_named_placeholders_per_locale() {
        let key = k::common::FAILED_WITH;
        assert_eq!(key.name(), "common.failed_with");
        assert_eq!(
            format_in(Locale::En, key, &[("error", &"timeout")]),
            "Failed: timeout"
        );
        assert_eq!(
            format_in(Locale::ZhHans, key, &[("error", &"timeout")]),
            "失败：timeout"
        );
        assert_eq!(text_in(Locale::En, k::common::RETRY), "Retry");
    }

    #[test]
    fn renders_entries_named_by_another_process() {
        let key = k::common::FAILED_WITH;
        assert_eq!(Key::from_name(key.name()), Some(key));
        assert_eq!(Key::from_name("common.no_such_entry"), None);
        assert_eq!(
            render_in(
                Locale::ZhHans,
                "common.failed_with",
                &[("error", "timeout")]
            )
            .as_deref(),
            Some("失败：timeout")
        );
        assert_eq!(
            render_in(Locale::En, "common.retry", &[]).as_deref(),
            Some("Retry")
        );
        // A peer's arguments must fill the entry exactly; otherwise its own text shows.
        assert_eq!(render_in(Locale::En, "common.failed_with", &[]), None);
        assert_eq!(
            render_in(Locale::En, "common.retry", &[("extra", "x")]),
            None
        );
        assert_eq!(render_in(Locale::En, "nope", &[]), None);
    }

    #[test]
    fn literal_braces_survive() {
        assert_eq!(
            format_in(Locale::En, k::common::FAILED_WITH, &[("error", &"{x}")]),
            "Failed: {x}"
        );
    }
}
