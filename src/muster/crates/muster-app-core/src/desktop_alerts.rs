//! Optional private desktop notifications. A shell receives no target IDs,
//! text, credentials or approval capability. Activation can only raise its
//! own window. Ordinary shells still receive the existing Notify effect.
use crate::{Ctx, State, app::Screen};
use muster_proto::v1;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Question,
    Join,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Show(Kind),
    Withdraw(Kind),
}

pub trait Sink {
    fn on_alert(&self, event: Event);
}

/// At most the most recent notification per category. Matches the two
/// replaceable banners even if many requests arrive while the app is hidden.
#[derive(Default)]
pub(crate) struct Pending {
    question: Option<(String, String, String)>,
    join: Option<(String, v1::PendingJoin)>,
}

pub(crate) fn question(state: &mut State, ctx: &Ctx, id: &str) -> bool {
    let Some(sink) = ctx.shell.desktop_alerts() else {
        return false;
    };
    if state.on_path(Screen::Chat)
        && let Some((host, session)) = state.chat_target()
    {
        state.alerts.question = Some((host, session, id.into()));
        sink.on_alert(Event::Show(Kind::Question));
    }
    true
}

pub(crate) fn join(state: &mut State, ctx: &Ctx, request: &v1::PendingJoin) -> bool {
    let Some(sink) = ctx.shell.desktop_alerts() else {
        return false;
    };
    if state.can_invite()
        && let Some(network) = &state.network
    {
        state.alerts.join = Some((network.network_id.clone(), request.clone()));
        sink.on_alert(Event::Show(Kind::Join));
    }
    true
}

pub(crate) fn retire_stale(state: &mut State, ctx: &Ctx) {
    if let Some((host, session, id)) = &state.alerts.question
        && !(state.on_path(Screen::Chat)
            && state.chat.as_ref().is_some_and(|chat| {
                chat.device == *host
                    && chat.session.id == *session
                    && chat
                        .interactions
                        .iter()
                        .any(|item| item.id == *id && !item.optional)
            }))
    {
        state.alerts.question = None;
        if let Some(sink) = ctx.shell.desktop_alerts() {
            sink.on_alert(Event::Withdraw(Kind::Question));
        }
    }
    if let Some((network, request)) = &state.alerts.join
        && !(state.can_invite()
            && state
                .network
                .as_ref()
                .is_some_and(|n| n.network_id == *network)
            && state.pending.contains(request))
    {
        state.alerts.join = None;
        if let Some(sink) = ctx.shell.desktop_alerts() {
            sink.on_alert(Event::Withdraw(Kind::Join));
        }
    }
}

/// Opt-in is specific to this desktop profile. A missing or unreadable
/// marker is off. The shell only loads it after taking the viewer lock.
pub struct Preference {
    file: PathBuf,
    enabled: bool,
}

impl Preference {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("desktop-alerts");
        let enabled = file
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 0);
        Self { file, enabled }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set(&mut self, enabled: bool) -> io::Result<()> {
        if enabled && !self.enabled {
            std::fs::File::create_new(&self.file)?;
        } else if !enabled
            && let Err(e) = std::fs::remove_file(&self.file)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        self.enabled = enabled;
        Ok(())
    }
}
