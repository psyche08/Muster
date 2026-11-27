//! Session titles and title lookups.

use crate::*;

impl AgentService {
    // Codex's index is read on every scan. A viewer opened before its rename
    // must not replace that current name with the original prompt.
    pub(crate) fn refine_catalog_title(d: &mut Discovered, title: String, custom: bool) {
        if d.provider != crate::codex::PROVIDER || d.meta.title.starts_with("session ") {
            d.meta.title = title;
            d.custom_title = custom;
        }
    }

    /// Codex uses its current index; transcript-named providers use their viewer.
    pub(crate) fn title_locked<'a>(inner: &'a Inner, d: &'a Discovered) -> &'a str {
        if let Some(title) = inner
            .sections
            .titles
            .get(&(d.provider.as_str().into(), d.id.clone()))
        {
            return title;
        }
        if d.provider == crate::codex::PROVIDER {
            return &d.meta.title;
        }
        inner
            .open
            .get(&d.id)
            .map_or(d.meta.title.as_str(), |open| open.meta.title.as_str())
    }

    /// Resolve a desktop title only when it identifies exactly one Codex
    /// session. Recency is not evidence of which same-named thread is visible.
    pub fn codex_session_by_title(&self, title: &str) -> Option<String> {
        self.native_session_by_title("codex", title)
    }

    pub fn native_session_by_title(&self, provider: &str, title: &str) -> Option<String> {
        if title.trim().is_empty() {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        // Compare the titles sessions are shown with (an open viewer's is the
        // newest), the same one a caller got for its target.
        let mut matches = inner.catalog.values().filter(|d| {
            !d.hidden && d.provider.as_str() == provider && Self::title_locked(&inner, d) == title
        });
        let session = matches.next()?;
        matches.next().is_none().then(|| session.id.clone())
    }

    /// Navigation labels belong to the desktop catalog. Transcript titles can
    /// survive a rename (notably Claude side chats) and must not make a current
    /// unique desktop row ambiguous. This grants no write authority.
    pub fn native_navigation_title(&self, id: &str) -> Option<(String, bool)> {
        let target = self.session(id)?;
        if target.provider == "claude" {
            // Local Claude navigates only through UUID mapping, including when
            // titles are duplicated, renamed, absent, or unreadable.
            return Some((String::new(), false));
        }
        let unique = self
            .native_session_by_title(&target.provider, &target.title)
            .as_deref()
            == Some(id);
        Some((target.title, unique))
    }
}
