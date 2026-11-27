//! What one desktop app needs code for (ADR 0341): the per-app half of a
//! provider, beside the data half its profile carries. The service asks a
//! provider's driver instead of comparing the provider to a known app, so
//! an app whose profile says everything needs no driver at all.

use std::borrow::Cow;
use std::path::PathBuf;

use crate::AgentConfig;
use crate::jsonl::Hooks;
use crate::model::Provider;
use crate::receipt::Receipt;
use crate::viewer::Discovered;

mod drivers;

/// One app's code. Every method has the answer of an app that needs none.
pub trait AppDriver: Send + Sync {
    /// What the record grammar of a JSONL source cannot say; `None` for a
    /// source that is not JSONL.
    fn hooks(&self) -> Option<&'static dyn Hooks> {
        None
    }

    /// Where the app keeps its sessions on this machine, as configured.
    fn home<'a>(&self, _config: &'a AgentConfig) -> Option<&'a PathBuf> {
        None
    }

    /// Whether a slash command typed into the app's composer runs when
    /// sent, instead of reaching the model as text.
    fn typed_commands(&self) -> bool {
        false
    }

    /// The delivery receipt for a prompt sent to `session`, when the app
    /// keeps its sessions as something other than a transcript to tail.
    fn receipt(&self, _session: &Discovered, _text: &str) -> Option<std::io::Result<Receipt>> {
        None
    }

    /// A prompt as the app's composer shows it, when that differs from the
    /// text the transcript records.
    fn display_prompt<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

/// The driver of an app whose profile says everything.
struct Profiled;

impl AppDriver for Profiled {}

static PROFILED: Profiled = Profiled;

impl Provider {
    /// The app's code.
    pub fn driver(self) -> &'static dyn AppDriver {
        match drivers::DRIVERS.iter().find(|(named, _)| *named == self) {
            Some((_, driver)) => *driver,
            None => &PROFILED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every registered driver belongs to a profiled app, once, and a JSONL
    /// source has hooks exactly when its profile has a record grammar.
    #[test]
    fn drivers_match_the_profiles() {
        for (i, (provider, _)) in drivers::DRIVERS.iter().enumerate() {
            assert!(Provider::all().any(|p| p == *provider));
            assert!(
                drivers::DRIVERS[..i].iter().all(|(p, _)| p != provider),
                "{provider:?} is registered twice"
            );
        }
        for provider in Provider::all() {
            assert_eq!(
                provider.driver().hooks().is_some(),
                provider.profile().records.is_some(),
                "{provider:?}"
            );
        }
    }
}
