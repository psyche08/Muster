//! Report a problem (ADR 0022). The owner picks a device and some of its
//! sessions; the device prepares the report (its log tails and those
//! sessions, redacted there) and the shell shows every file for review. Only
//! an explicit submit has the device sign it and send it to the collector,
//! which files it as an issue in the owner's private repository.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;

/// Sessions offered for one device at most.
const SESSIONS: usize = 50;

#[derive(Clone, Debug, Default)]
pub struct ReportState {
    pub device_id: String,
    pub selected: Vec<String>,
    pub preparing: bool,
    /// The device that prepared it, its report id, and its files.
    pub prepared: Option<(String, String, Vec<v1::ReportFile>)>,
    pub submitting: bool,
    pub issue_url: String,
    pub error: String,
    /// The latest request; an older answer is dropped.
    pub seq: u64,
}

fn devices(state: &State) -> Vec<app::ReportDevice> {
    state
        .reachable_service_devices()
        .into_iter()
        .filter(|m| {
            crate::render::host_services(state, &m.device_id)
                .is_some_and(|(_, services)| services.iter().any(|s| s == muster_proto::REPORTS))
        })
        .map(|m| app::ReportDevice {
            device_id: m.device_id,
            name: m.name,
        })
        .collect()
}

fn sessions(state: &State, device: &str) -> Vec<app::ReportSession> {
    let mut seen = std::collections::HashSet::new();
    let mut sessions: Vec<&v1::AgentSession> = state
        .agents
        .sections
        .iter()
        .flat_map(|s| s.rows.iter().filter_map(|r| r.session.as_ref()))
        .chain(state.agents.sessions.iter())
        .filter(|s| s.device_id == device && seen.insert(s.id.clone()))
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_unix));
    sessions
        .into_iter()
        .take(SESSIONS)
        .map(|s| app::ReportSession {
            id: s.id.clone(),
            title: s.title.clone(),
            provider: s.provider.clone(),
            updated_unix: s.updated_unix,
        })
        .collect()
}

pub(crate) fn view(state: &State) -> Option<app::ReportView> {
    let report = state.report.as_ref()?;
    let files = match &report.prepared {
        Some((device, _, files)) if *device == report.device_id => files.clone(),
        _ => Vec::new(),
    };
    Some(app::ReportView {
        devices: devices(state),
        device_id: report.device_id.clone(),
        sessions: sessions(state, &report.device_id),
        selected: report.selected.clone(),
        preparing: report.preparing,
        files,
        submitting: report.submitting,
        issue_url: report.issue_url.clone(),
        error: report.error.clone(),
    })
}

pub(super) fn action(state: &mut State, ctx: &Ctx, a: app::ReportAction) {
    use app::report_action::Kind;
    match a.kind() {
        Kind::Open => open(state, a),
        Kind::Prepare => prepare(state, ctx, a),
        Kind::Submit => submit(state, ctx, a.title),
        Kind::Close => state.report = None,
    }
}

fn open(state: &mut State, a: app::ReportAction) {
    let devices = devices(state);
    let has = |id: &str| devices.iter().any(|d| d.device_id == id);
    let device = [a.device_id.as_str(), state.agents.device_id.as_str()]
        .into_iter()
        .find(|id| !id.is_empty() && has(id))
        .map(str::to_owned)
        .or_else(|| devices.first().map(|d| d.device_id.clone()))
        .unwrap_or_default();
    state.report = Some(ReportState {
        device_id: device,
        selected: a.sessions,
        ..Default::default()
    });
}

fn prepare(state: &mut State, ctx: &Ctx, a: app::ReportAction) {
    let known = devices(state).iter().any(|d| d.device_id == a.device_id);
    let Some(report) = state.report.as_mut() else {
        return;
    };
    if !known {
        report.error = t!(report::CHOOSE_DEVICE);
        return;
    }
    if a.sessions.is_empty() && !a.logs {
        report.error = t!(report::CHOOSE_SESSION_OR_LOGS);
        return;
    }
    report.device_id = a.device_id.clone();
    report.selected = a.sessions.clone();
    report.preparing = true;
    report.prepared = None;
    report.issue_url.clear();
    report.error.clear();
    state.report_seq += 1;
    report.seq = state.report_seq;
    let seq = report.seq;
    let device = a.device_id;
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let request = v1::ReportPrepareRequest {
        sessions: a.sessions,
        description: a.description,
        logs: a.logs,
    };
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(&client, Req::ReportPrepare(request)).await? {
                Resp::ReportPrepared(prepared) => Ok(prepared),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::ReportPrepared {
            seq,
            device,
            result,
        }
    });
}

pub(super) fn prepared(
    state: &mut State,
    seq: u64,
    device: String,
    result: Result<v1::ReportPrepared, Error>,
) {
    let Some(report) = state.report.as_mut().filter(|r| r.seq == seq) else {
        return;
    };
    report.preparing = false;
    match result {
        Ok(prepared) => report.prepared = Some((device, prepared.report, prepared.files)),
        Err(error) => report.error = error.shown(),
    }
}

fn submit(state: &mut State, ctx: &Ctx, title: String) {
    let Some(report) = state.report.as_mut() else {
        return;
    };
    let Some((device, id, _)) = report.prepared.clone() else {
        report.error = t!(report::PREPARE_FIRST);
        return;
    };
    if report.submitting {
        return;
    }
    report.submitting = true;
    report.error.clear();
    state.report_seq += 1;
    report.seq = state.report_seq;
    let seq = report.seq;
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::ReportSubmit(v1::ReportSubmitRequest { report: id, title }),
            )
            .await?
            {
                Resp::ReportFiled(filed) => Ok(filed),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::ReportFiled { seq, result }
    });
}

pub(super) fn filed(state: &mut State, seq: u64, result: Result<v1::ReportFiled, Error>) {
    let Some(report) = state.report.as_mut().filter(|r| r.seq == seq) else {
        return;
    };
    report.submitting = false;
    match result {
        Ok(filed) => {
            // A report is filed once; another needs preparing again.
            report.prepared = None;
            report.issue_url = filed.issue_url;
        }
        Err(error) => report.error = error.shown(),
    }
}
