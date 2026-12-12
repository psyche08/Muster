//! Session titles and title lookups.

use crate::*;

impl AgentService {
    // An app's index of names is read on every scan. A viewer opened before its rename
    // must not replace that current name with the original prompt.
    pub(crate) fn refine_catalog_title(d: &mut Discovered, title: String, custom: bool) {
        if !d.provider.driver().index_titles() || d.meta.title.starts_with("session ") {
            d.meta.title = title;
            d.custom_title = custom;
        }
    }

    /// An app with an index of names uses it; transcript-named apps use their viewer.
    pub(crate) fn title_locked<'a>(inner: &'a Inner, d: &'a Discovered) -> &'a str {
        if let Some(title) = inner
            .sections
            .titles
            .get(&(d.provider.as_str().into(), d.id.clone()))
        {
            return title;
        }
        if d.provider.driver().index_titles() {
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

    /// Whether the app lists the session as a row of its own, where a
    /// title can find it.
    fn has_own_row(d: &Discovered) -> bool {
        !d.hidden && d.relation != "sidechat"
    }

    pub fn native_session_by_title(&self, provider: &str, title: &str) -> Option<String> {
        if title.trim().is_empty() {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        // Compare the titles sessions are shown with (an open viewer's is the
        // newest), the same one a caller got for its target. Only a session
        // with a row of its own in the app's list can share it: a subagent
        // or a side chat its parent attached (ADR 0383) has none, and a Codex
        // side chat carries its parent's name (ADR 0461).
        let mut matches = inner.catalog.values().filter(|d| {
            Self::has_own_row(d)
                && d.provider.as_str() == provider
                && Self::title_locked(&inner, d) == title
        });
        let session = matches.next()?;
        matches.next().is_none().then(|| session.id.clone())
    }

    /// Navigation labels belong to the desktop catalog. Transcript titles can
    /// survive a rename (notably Claude side chats) and must not make a current
    /// unique desktop row ambiguous. This grants no write authority.
    pub fn native_navigation_title(&self, id: &str) -> Option<(String, bool)> {
        let target = self.session(id)?;
        if Provider::parse(&target.provider).is_some_and(|p| !p.driver().navigates_by_title()) {
            return Some((String::new(), false));
        }
        let unique = self
            .native_session_by_title(&target.provider, &target.title)
            .as_deref()
            == Some(id);
        Some((target.title, unique))
    }
}
