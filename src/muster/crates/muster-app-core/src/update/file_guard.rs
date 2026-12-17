//! macOS file protection settings (ADR 0378).
//!
//! Shared Rust owns the whole page: what the extension's install state
//! means, the rule draft and its validation (muster-fileguard), when to ask
//! the OS again, and every label. The shell performs four effects (status,
//! activate, deactivate, apply) and reports facts; it never decides whether
//! a rule is valid or what an install state means.
//!
//! The draft can also leave as a configuration profile that forces it (ADR
//! 0501): the core writes the profile and asks the shell to open it, and
//! the extension reads the policy once System Settings installs it.
//!
//! Before the extension is installed the page edits a draft of its own,
//! which starts as the default policy (ADR 0522): the agents' folders,
//! with the processes to stop still to be listed. Installed as a profile
//! first, it is in force from the extension's first event. For a Mac an
//! MDM server manages, the page also saves the profile that allows the
//! extension and grants it Full Disk Access, for the server to deliver.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Allowed, ClientState, DEFAULT_PATHS, DroppedRule, ExtensionStatus, Field, Mode, Operation,
    READ_GUARDS, Rule, RuleError, RuleSet, Scope, SigningTeam, access_profile, policy_profile,
};
use muster_i18n::{k, t};
use muster_proto::app::file_guard_action::Action;
use muster_proto::app::file_guard_effect::Action as EffectAction;
use muster_proto::app::file_guard_facts::Outcome;
use muster_proto::app::file_guard_view::State as Phase;

use super::*;

/// How often, and how many times, the page asks again while the user is
/// expected to act in System Settings.
const POLL_INTERVAL: Duration = Duration::from_secs(5);
const POLLS: u32 = 60;
const MAX_SHOWN_EVENTS: usize = 20;
/// System Settings › General › Device Management, where a downloaded
/// profile waits to be installed.
const DEVICE_MANAGEMENT_URL: &str =
    "x-apple.systempreferences:com.apple.Profiles-Settings.extension";
const PROFILE_FILE: &str = "Muster File Access Policy.mobileconfig"; // i18n: a file name, not shown as text
const ACCESS_PROFILE_FILE: &str = "Muster File Protection Access.mobileconfig"; // i18n: a file name, not shown as text

/// The effect in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Status,
    Activate,
    Deactivate,
    Apply,
}

impl Step {
    fn action(self) -> EffectAction {
        match self {
            Step::Status => EffectAction::Status,
            Step::Activate => EffectAction::Activate,
            Step::Deactivate => EffectAction::Deactivate,
            Step::Apply => EffectAction::Apply,
        }
    }
}

/// What the page asks the shell for next.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Effect(Step, Vec<u8>),
    OpenUrl(String),
    /// Write this configuration profile and open it.
    Profile(Vec<u8>),
    /// Save this profile for an MDM server and show where it is.
    AccessProfile(Vec<u8>),
}

#[derive(Debug)]
struct Editor {
    /// The rule being changed; None for a new one.
    original: Option<String>,
    rule: app::FileGuardRuleView,
    error: Option<RuleError>,
}

#[derive(Debug, Default)]
pub struct FileGuard {
    busy: Option<Step>,
    facts: Option<app::FileGuardFacts>,
    status: Option<ExtensionStatus>,
    status_error: String,
    /// The last activation or deactivation's outcome and error.
    outcome: Option<(Step, Outcome, String)>,
    draft: Vec<Rule>,
    base_revision: u64,
    loaded: bool,
    dirty: bool,
    editor: Option<Editor>,
    message: String,
    polls_left: u32,
    pub(crate) poll_pending: bool,
    /// The rules of the profile last handed to System Settings, until the
    /// extension reports them forced.
    profile: Option<Vec<Rule>>,
    /// The default policy, resolved on this Mac: the draft while the
    /// extension has no rules (ADR 0522).
    defaults: Option<Vec<Rule>>,
}

impl FileGuard {
    /// `resolve` turns a typed path into the real path the kernel reports
    /// (home expansion, symlinks, on-disk case) and what the disk says
    /// about it ([`resolve_path`]).
    pub fn intent(
        &mut self,
        action: &app::FileGuardAction,
        resolve: &dyn Fn(&str) -> Resolved,
    ) -> Option<Request> {
        let kind = Action::try_from(action.action).ok()?;
        if self.defaults.is_none() {
            self.defaults = Some(default_rules(resolve));
            if !self.loaded && !self.dirty {
                self.draft = self.base_rules();
            }
        }
        match kind {
            Action::Refresh => {
                self.polls_left = POLLS;
                self.request(Step::Status, Vec::new())
            }
            Action::Install if self.can_install() => {
                self.message.clear();
                self.polls_left = POLLS;
                self.request(Step::Activate, Vec::new())
            }
            Action::Uninstall if self.can_uninstall() => {
                self.message.clear();
                self.polls_left = POLLS;
                self.request(Step::Deactivate, Vec::new())
            }
            Action::Install | Action::Uninstall => None,
            Action::Edit if self.can_edit() => {
                let original = self.draft.iter().find(|r| r.id == action.rule_id);
                self.editor = Some(Editor {
                    original: original.map(|r| r.id.clone()),
                    rule: original.map(rule_view).unwrap_or_else(new_rule_view),
                    error: None,
                });
                None
            }
            Action::SaveRule => {
                self.save(action.rule.clone().unwrap_or_default(), resolve);
                None
            }
            Action::CancelEdit => {
                self.editor = None;
                None
            }
            Action::Remove if self.can_edit() => {
                let before = self.draft.len();
                self.draft.retain(|r| r.id != action.rule_id);
                self.dirty |= self.draft.len() != before;
                None
            }
            Action::Edit | Action::Remove => None,
            Action::Apply if self.can_apply() => {
                let set = RuleSet::new(self.base_revision + 1, self.draft.clone());
                match set.normalize() {
                    Ok(set) => {
                        self.message.clear();
                        self.request(Step::Apply, set.to_json())
                    }
                    Err(error) => {
                        self.message = error.message;
                        None
                    }
                }
            }
            Action::Apply => None,
            Action::Discard => {
                self.draft = self.base_rules();
                if let Some(status) = &self.status {
                    self.base_revision = status.rules.revision;
                }
                self.dirty = false;
                self.editor = None;
                self.message.clear();
                None
            }
            Action::OpenSettings => self.settings_url().map(Request::OpenUrl),
            Action::InstallProfile if self.can_install_profile() => {
                let set = RuleSet::new(self.base_revision + 1, self.draft.clone());
                match set.normalize() {
                    Ok(set) => {
                        // Before the extension: install it next.
                        self.message = if self.local() {
                            t!(file_guard::PROFILE_OPENED_FIRST)
                        } else {
                            t!(file_guard::PROFILE_OPENED)
                        };
                        self.profile = Some(set.rules.clone());
                        self.polls_left = POLLS;
                        Some(Request::Profile(policy_profile(
                            &set,
                            muster_i18n::text(k::file_guard::PROFILE_NAME),
                            muster_i18n::text(k::file_guard::PROFILE_DESCRIPTION),
                        )))
                    }
                    Err(error) => {
                        self.message = error.message;
                        None
                    }
                }
            }
            Action::InstallProfile => None,
            Action::ExportAccessProfile if self.can_export_access_profile() => {
                let team = self
                    .facts
                    .as_ref()
                    .map(|f| f.team.as_str())
                    .unwrap_or_default();
                access_profile(
                    team,
                    muster_i18n::text(k::file_guard::ACCESS_PROFILE_NAME),
                    muster_i18n::text(k::file_guard::ACCESS_PROFILE_DESCRIPTION),
                )
                .map(Request::AccessProfile)
            }
            Action::ExportAccessProfile => None,
        }
    }

    /// What the page shows as the rules when nothing has been changed: the
    /// extension's, or the default policy while it has none (none
    /// installed, or none set yet) and no profile forces them.
    fn base_rules(&self) -> Vec<Rule> {
        match &self.status {
            Some(status) if status.managed || !status.rules.rules.is_empty() => {
                status.rules.rules.clone()
            }
            _ => self.defaults.clone().unwrap_or_default(),
        }
    }

    fn access_profile_saved(&mut self, path: &Path) {
        self.message = t!(
            file_guard::ACCESS_PROFILE_SAVED,
            path = path.display().to_string()
        );
    }

    fn access_profile_failed(&mut self, error: &str) {
        self.message = t!(file_guard::ACCESS_PROFILE_FAILED, error = error);
    }

    fn profile_failed(&mut self, error: &str) {
        self.profile = None;
        self.message = t!(file_guard::PROFILE_FAILED, error = error);
    }

    fn request(&mut self, step: Step, rules: Vec<u8>) -> Option<Request> {
        if self.busy.is_some() {
            return None;
        }
        self.busy = Some(step);
        Some(Request::Effect(step, rules))
    }

    fn save(&mut self, typed: app::FileGuardRuleView, resolve: &dyn Fn(&str) -> Resolved) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.rule = typed.clone();
        let id = editor
            .original
            .clone()
            .unwrap_or_else(|| RuleSet::next_id(&self.draft));
        let result = to_rule(&typed, id.clone(), resolve).and_then(|rule| {
            let mut next = self.draft.clone();
            match next
                .iter_mut()
                .find(|r| Some(&r.id) == editor.original.as_ref())
            {
                Some(slot) => *slot = rule,
                None => next.push(rule),
            }
            RuleSet::new(self.base_revision, next)
                .normalize()
                .map(|set| set.rules)
        });
        match result {
            Ok(rules) => {
                // The editor's hints are gone once the rule is saved: what
                // saving added, and what the saved rule costs, are said on
                // the page.
                self.message = rules
                    .iter()
                    .find(|r| r.id == id)
                    .map(|rule| saved_message(&typed, rule))
                    .unwrap_or_default();
                self.draft = rules;
                self.dirty = true;
                self.editor = None;
            }
            Err(error) => editor.error = Some(error),
        }
    }

    pub fn effect_result(&mut self, step: Step, result: &app::EffectResult) -> Option<Request> {
        if self.busy == Some(step) {
            self.busy = None;
        }
        let facts = app::FileGuardFacts::decode(result.data.as_slice()).unwrap_or_default();
        let error = if result.error.is_empty() {
            facts.error.clone()
        } else {
            result.error.clone()
        };
        match step {
            Step::Status => {
                self.observe(facts);
                if !result.ok && !error.is_empty() {
                    self.message = error;
                }
                None
            }
            Step::Activate | Step::Deactivate => {
                let outcome = if result.ok {
                    facts.outcome()
                } else {
                    Outcome::Failed
                };
                self.message = match (step, outcome) {
                    (_, Outcome::Failed) => t!(file_guard::REQUEST_REFUSED, error = error),
                    (Step::Activate, Outcome::NeedsApproval) => t!(file_guard::ALLOW_IN_SETTINGS),
                    (_, Outcome::AfterReboot) => t!(file_guard::AFTER_REBOOT),
                    (Step::Activate, _) => t!(file_guard::INSTALLED),
                    _ => t!(file_guard::UNINSTALLED),
                };
                self.outcome = Some((step, outcome, error));
                self.request(Step::Status, Vec::new())
            }
            Step::Apply => {
                if result.ok && facts.applied {
                    self.dirty = false;
                    self.message = t!(file_guard::RULES_APPLIED);
                } else {
                    self.message = t!(
                        file_guard::RULES_REFUSED,
                        error = if error.is_empty() {
                            muster_i18n::text(k::file_guard::NO_ANSWER)
                        } else {
                            &error
                        }
                    );
                }
                self.request(Step::Status, Vec::new())
            }
        }
    }

    fn observe(&mut self, facts: app::FileGuardFacts) {
        self.status = None;
        self.status_error.clear();
        if facts.reachable {
            match ExtensionStatus::parse(&facts.status) {
                Ok(status) => {
                    // The profile handed to System Settings is in force:
                    // the draft it carried is no longer a change.
                    if status.managed && self.profile.as_ref() == Some(&status.rules.rules) {
                        self.profile = None;
                        if self.dirty && self.draft == status.rules.rules {
                            self.dirty = false;
                        }
                        self.message = t!(file_guard::RULES_APPLIED);
                    }
                    let revision = status.rules.revision;
                    self.loaded = true;
                    self.status = Some(status);
                    if !self.dirty {
                        self.draft = self.base_rules();
                        self.base_revision = revision;
                    }
                }
                Err(error) => self.status_error = error,
            }
        }
        // An installation the system finished supersedes the last request.
        if facts.installed.iter().any(|i| i.enabled) || facts.reachable {
            if matches!(self.outcome, Some((Step::Activate, _, _))) {
                self.outcome = None;
            }
        } else if matches!(self.outcome, Some((Step::Deactivate, _, _))) {
            self.outcome = None;
        }
        self.facts = Some(facts);
    }

    /// Ask again while the user is expected to act in System Settings.
    pub fn wants_poll(&self) -> bool {
        self.polls_left > 0
            && self.busy.is_none()
            && (self.profile.is_some()
                || matches!(
                    self.phase().0,
                    Phase::AwaitingApproval
                        | Phase::NeedsFullDiskAccess
                        | Phase::Uninstalling
                        | Phase::Error
                ))
    }

    pub fn poll(&mut self) -> Option<Request> {
        if !self.wants_poll() {
            return None;
        }
        self.polls_left -= 1;
        self.request(Step::Status, Vec::new())
    }

    fn embedded(&self) -> bool {
        self.facts.as_ref().is_some_and(|f| f.embedded)
    }

    fn enabled_version(&self) -> Option<&str> {
        self.facts.as_ref().and_then(|f| {
            f.installed
                .iter()
                .find(|i| i.enabled && !i.uninstalling)
                .map(|i| i.version.as_str())
        })
    }

    fn installed_any(&self) -> bool {
        self.facts.as_ref().is_some_and(|f| {
            f.reachable || f.installed.iter().any(|i| i.enabled || i.awaiting_approval)
        })
    }

    fn can_install(&self) -> bool {
        let Some(facts) = self.facts.as_ref().filter(|f| f.embedded) else {
            return false;
        };
        self.busy.is_none()
            && self
                .enabled_version()
                .is_none_or(|version| version != facts.bundle_version)
    }

    fn can_uninstall(&self) -> bool {
        self.busy.is_none() && self.embedded() && self.installed_any()
    }

    /// No extension runs to ask: the draft is the page's own, for a
    /// profile installed before the extension (ADR 0522).
    fn local(&self) -> bool {
        match self.phase().0 {
            Phase::NotInstalled | Phase::AwaitingApproval => true,
            // A refused activation leaves no extension to ask either: the
            // draft and its profile stay on the page.
            Phase::Error => {
                matches!(self.outcome, Some((Step::Activate, Outcome::Failed, _)))
                    && self.facts.as_ref().is_some_and(|f| !f.reachable)
                    && self.enabled_version().is_none()
            }
            _ => false,
        }
    }

    /// The extension decides who may change its rules; it says so in its
    /// status for the account asking. Before it runs, the draft is only a
    /// profile's, which System Settings installs for an administrator.
    fn can_edit(&self) -> bool {
        self.busy.is_none()
            && (self.local()
                || (self.loaded
                    && self.phase().0 == Phase::Active
                    && self.status.as_ref().is_some_and(|s| s.editable)))
    }

    /// A profile forces the rules: only a newer profile replaces them.
    fn can_apply(&self) -> bool {
        self.can_edit() && !self.local() && self.dirty && self.editor.is_none() && !self.managed()
    }

    fn managed(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.managed)
    }

    /// The draft as a profile: whoever may manage the rules, once there is
    /// a rule that stops something.
    fn can_install_profile(&self) -> bool {
        self.can_edit() && self.editor.is_none() && self.draft.iter().any(|r| !r.inert())
    }

    /// A signed build can describe its own extension for an MDM server.
    fn can_export_access_profile(&self) -> bool {
        self.busy.is_none()
            && self
                .facts
                .as_ref()
                .is_some_and(|f| f.embedded && !f.team.is_empty())
    }

    fn settings_url(&self) -> Option<String> {
        let os_major = self.facts.as_ref().map(|f| f.os_major).unwrap_or(0);
        match self.phase().0 {
            Phase::AwaitingApproval if os_major >= 15 => {
                Some("x-apple.systempreferences:com.apple.LoginItems-Settings.extension".into())
            }
            Phase::AwaitingApproval => {
                Some("x-apple.systempreferences:com.apple.preference.security?General".into())
            }
            Phase::NeedsFullDiskAccess => Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles".into(),
            ),
            _ => None,
        }
    }

    /// The state, its one-line status and what to do next.
    fn phase(&self) -> (Phase, String, String) {
        let Some(facts) = &self.facts else {
            return (Phase::Checking, t!(file_guard::CHECKING), String::new());
        };
        // An extension installed by another build keeps enforcing its rules
        // after this one replaced the app; it is shown as it is.
        if !facts.embedded && !facts.reachable {
            return (
                Phase::Unavailable,
                t!(file_guard::UNAVAILABLE),
                t!(file_guard::UNAVAILABLE_DETAIL),
            );
        }
        if let Some((_, Outcome::AfterReboot, _)) = &self.outcome {
            return (
                Phase::RebootRequired,
                t!(file_guard::REBOOT_REQUIRED),
                t!(file_guard::REBOOT_REQUIRED_DETAIL),
            );
        }
        let enabled = self.enabled_version().is_some();
        if !enabled && !facts.reachable {
            if facts.installed.iter().any(|i| i.awaiting_approval) {
                return (
                    Phase::AwaitingApproval,
                    t!(file_guard::AWAITING_APPROVAL),
                    if facts.os_major >= 15 {
                        t!(file_guard::AWAITING_APPROVAL_LOGIN_ITEMS)
                    } else {
                        t!(file_guard::AWAITING_APPROVAL_SECURITY)
                    },
                );
            }
            if facts.installed.iter().any(|i| i.uninstalling) {
                return (
                    Phase::Uninstalling,
                    t!(file_guard::UNINSTALLING),
                    t!(file_guard::UNINSTALLING_DETAIL),
                );
            }
            if let Some((Step::Activate, Outcome::Failed, error)) = &self.outcome {
                return (Phase::Error, t!(file_guard::INSTALL_FAILED), error.clone());
            }
            let detail = if facts.properties_known || facts.error.is_empty() {
                t!(file_guard::NOT_INSTALLED_DETAIL)
            } else {
                facts.error.clone()
            };
            return (Phase::NotInstalled, t!(file_guard::NOT_INSTALLED), detail);
        }
        if !facts.reachable {
            return (
                Phase::Error,
                t!(file_guard::NOT_RESPONDING),
                t!(file_guard::NOT_RESPONDING_DETAIL),
            );
        }
        let Some(status) = &self.status else {
            return (
                Phase::Error,
                t!(file_guard::STATUS_UNREADABLE),
                self.status_error.clone(),
            );
        };
        let rules = status.rules.rules.len();
        match status.client {
            ClientState::Running => {
                let mut notes = Vec::new();
                if !status.load_error.is_empty() {
                    notes.push(t!(file_guard::RULES_UNREADABLE, error = status.load_error));
                }
                if status.managed {
                    notes.push(t!(file_guard::MANAGED));
                }
                if !status.policy_error.is_empty() {
                    notes.push(t!(file_guard::POLICY_REFUSED, error = status.policy_error));
                }
                // The notices name paths and processes: only for the account
                // that manages the rules (the extension leaves them out for
                // others too).
                if status.editable && !status.dropped_rules.is_empty() {
                    notes.push(dropped_notice(&status.dropped_rules));
                }
                if !facts.embedded {
                    notes.push(t!(file_guard::ANOTHER_BUILD));
                }
                if !status.editable {
                    notes.push(match status.owner {
                        Some(uid) => t!(file_guard::OWNER_ACCOUNT, uid = uid),
                        None => t!(file_guard::ADMIN_ONLY),
                    });
                }
                if status.editable && !status.roots_notice.is_empty() {
                    notes.push(format!("{}。", status.roots_notice));
                }
                if status.cache_pending {
                    notes.push(t!(file_guard::CACHE_PENDING));
                }
                if self
                    .enabled_version()
                    .is_some_and(|v| v != facts.bundle_version)
                {
                    notes.push(t!(file_guard::VERSION_DIFFERS));
                }
                let detail = sentences(&notes);
                (
                    Phase::Active,
                    if rules == 0 {
                        t!(file_guard::ACTIVE_NO_RULES)
                    } else {
                        t!(file_guard::ACTIVE_RULES, rules = rules)
                    },
                    detail,
                )
            }
            ClientState::NotPermitted => (
                Phase::NeedsFullDiskAccess,
                t!(file_guard::NEEDS_FULL_DISK_ACCESS),
                t!(file_guard::NEEDS_FULL_DISK_ACCESS_DETAIL),
            ),
            ClientState::NotEntitled => (
                Phase::Error,
                t!(file_guard::NOT_ENTITLED),
                t!(file_guard::NOT_ENTITLED_DETAIL),
            ),
            ClientState::NotPrivileged => (
                Phase::Error,
                t!(file_guard::NOT_ROOT),
                status.client_detail.clone(),
            ),
            ClientState::Starting => (Phase::Error, t!(file_guard::STARTING), String::new()),
            ClientState::Failed => (
                Phase::Error,
                t!(file_guard::CLIENT_FAILED),
                status.client_detail.clone(),
            ),
        }
    }

    pub fn view(&self, now_ms: u64) -> app::FileGuardView {
        let (phase, status, detail) = self.phase();
        let installed_version = self.enabled_version();
        let settings_label = match phase {
            Phase::AwaitingApproval => muster_i18n::text(k::file_guard::OPEN_SETTINGS),
            Phase::NeedsFullDiskAccess => muster_i18n::text(k::file_guard::OPEN_FULL_DISK_ACCESS),
            _ => "",
        };
        let (editor, editor_error, editor_field) = match &self.editor {
            None => (None, String::new(), String::new()),
            Some(editor) => (
                Some(editor.rule.clone()),
                editor
                    .error
                    .as_ref()
                    .map(|e| e.message.clone())
                    .unwrap_or_default(),
                editor
                    .error
                    .as_ref()
                    .map(|e| field_key(e.field).to_string())
                    .unwrap_or_default(),
            ),
        };
        app::FileGuardView {
            visible: true,
            state: phase as i32,
            status,
            detail,
            busy: self.busy.is_some(),
            can_install: self.can_install(),
            install_label: if installed_version.is_some() {
                t!(file_guard::UPDATE_EXTENSION)
            } else {
                t!(file_guard::INSTALL_EXTENSION)
            },
            can_uninstall: self.can_uninstall(),
            settings_label: settings_label.into(),
            rules: self.draft.iter().map(rule_view).collect(),
            dirty: self.dirty,
            can_apply: self.can_apply(),
            can_edit: self.can_edit(),
            message: self.message.clone(),
            events: self
                .status
                .iter()
                .flat_map(|s| s.events.iter().rev())
                .take(MAX_SHOWN_EVENTS)
                .map(|e| app::FileGuardEventView {
                    time: ago(now_ms, e.unix_ms),
                    path: e.path.clone(),
                    operation: label(e.operation).into(),
                    process: if e.signing_id.is_empty() {
                        e.process.clone()
                    } else {
                        format!("{} ({})", e.process, e.signing_id)
                    },
                    denied: e.decision == muster_fileguard::Decision::Deny,
                    rule: e.rule.clone(),
                })
                .collect(),
            operations: Operation::ALL
                .into_iter()
                .map(|op| app::FileGuardOperationView {
                    key: op.key().into(),
                    label: label(op).into(),
                    default_on: op.default_on(),
                })
                .collect(),
            editor,
            editor_error,
            editor_field,
            allowed_hint: allowed_hint(self.editor.as_ref().map(|e| &e.rule)),
            can_install_profile: self.can_install_profile(),
            install_profile_label: if self.managed() {
                t!(file_guard::UPDATE_PROFILE)
            } else {
                t!(file_guard::INSTALL_PROFILE)
            },
            can_export_access_profile: self.can_export_access_profile(),
            refused_hint: muster_i18n::text(k::file_guard::REFUSED_HINT).into(),
            shows_rules: phase == Phase::Active || self.local(),
        }
    }
}

/// Runs whole sentences together as the display language writes them:
/// Chinese without a space between them, English with one.
fn sentences<S: std::borrow::Borrow<str>>(parts: &[S]) -> String {
    parts.join(match muster_i18n::locale() {
        muster_i18n::Locale::ZhHans => "",
        muster_i18n::Locale::En => " ",
    })
}

/// Separates the items of a list in the display language.
fn list_separator() -> &'static str {
    match muster_i18n::locale() {
        muster_i18n::Locale::ZhHans => "、",
        muster_i18n::Locale::En => ", ",
    }
}

/// What the page says once `rule` is saved from what the owner typed:
/// what saving turned on, and what the rule stops or exposes.
fn saved_message(typed: &app::FileGuardRuleView, rule: &Rule) -> String {
    let blocks_reading = rule.mode == Mode::Block && rule.operations.contains(&Operation::Read);
    let mut parts = Vec::new();
    // Saving turned on what blocking reading needs
    // (`muster_fileguard::READ_GUARDS`).
    if blocks_reading
        && READ_GUARDS
            .iter()
            .any(|guard| !typed.operations.iter().any(|key| key == guard.key()))
    {
        parts.push(muster_i18n::text(k::file_guard::SAVED_GUARDS_NOTE));
    }
    // The saved rule stops Time Machine.
    if stops_time_machine(rule) {
        parts.push(muster_i18n::text(k::file_guard::SAVED_SNAPSHOT_WARNING));
    }
    // A saved block rule that protects reading allows Apple's programs.
    if blocks_reading && rule.allow_platform_binaries {
        parts.push(muster_i18n::text(
            k::file_guard::SAVED_PLATFORM_READ_WARNING,
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        parts.insert(0, muster_i18n::text(k::file_guard::SAVED));
        sentences(&parts)
    }
}

/// The stored rules the extension left out, with what each was, so that
/// the owner can make it again.
fn dropped_notice(dropped: &[DroppedRule]) -> String {
    let mut notice = vec![t!(file_guard::DROPPED_NOTICE, count = dropped.len())];
    for rule in dropped {
        let (id, path) = (rule.text("id"), rule.text("path"));
        let settings = match serde_json::from_value::<Rule>(rule.rule.clone()) {
            Ok(stored) => {
                let scope = match stored.scope {
                    Scope::Subtree => muster_i18n::text(k::file_guard::SCOPE_SUBTREE),
                    Scope::Exact => muster_i18n::text(k::file_guard::SCOPE_EXACT),
                };
                let mode = match stored.mode {
                    Mode::Block => muster_i18n::text(k::file_guard::MODE_BLOCK),
                    Mode::Audit => muster_i18n::text(k::file_guard::MODE_AUDIT),
                };
                let operations = stored
                    .operations
                    .iter()
                    .map(|op| label(*op))
                    .collect::<Vec<_>>()
                    .join(list_separator());
                let mut allowed: Vec<String> =
                    stored.allowed.iter().map(ToString::to_string).collect();
                if stored.allow_platform_binaries {
                    allowed.push(t!(file_guard::ALLOW_PLATFORM));
                }
                let allowed = if let Some(refused) = &stored.refused {
                    let listed: Vec<String> = refused.iter().map(ToString::to_string).collect();
                    t!(
                        file_guard::REFUSES_ONLY,
                        processes = if listed.is_empty() {
                            t!(file_guard::NONE)
                        } else {
                            listed.join(list_separator())
                        }
                    )
                } else if allowed.is_empty() {
                    t!(file_guard::NONE)
                } else {
                    allowed.join(list_separator())
                };
                let note = if stored.note.is_empty() {
                    muster_i18n::text(k::file_guard::NONE)
                } else {
                    stored.note.as_str()
                };
                t!(
                    file_guard::DROPPED_SETTINGS,
                    scope = scope,
                    mode = mode,
                    operations = operations,
                    allowed = allowed,
                    note = note
                )
            }
            // A rule this build cannot read at all: as it was stored.
            Err(_) => serde_json::to_string(&rule.rule).unwrap_or_default(),
        };
        notice.push(t!(
            file_guard::DROPPED_RULE,
            id = id,
            path = path,
            reason = rule.reason,
            settings = settings
        ));
    }
    sentences(&notice)
}

/// Whether `rule` refuses Time Machine the snapshots of the startup disk: a
/// block rule there that protects reading, with neither both of Time
/// Machine's programs exempt nor Apple's programs allowed.
fn stops_time_machine(rule: &Rule) -> bool {
    let names = |list: &[Allowed], program: &str| {
        list.iter().any(|listed| {
            matches!(listed, Allowed::Signing { team: SigningTeam::Platform, id } if id == program)
        })
    };
    let programs = ["com.apple.backupd", "com.apple.backupd-helper"];
    let stops = match &rule.refused {
        // Only the processes it lists: Time Machine when it lists it.
        Some(refused) => programs.iter().any(|program| names(refused, program)),
        None => {
            !rule.allow_platform_binaries
                && !programs.iter().all(|program| names(&rule.allowed, program))
        }
    };
    rule.mode == Mode::Block
        && rule.operations.contains(&Operation::Read)
        && !muster_fileguard::within(&rule.path, "/Volumes")
        && stops
}

/// The exceptions hint for the rule in the editor, if any.
fn allowed_hint(rule: Option<&app::FileGuardRuleView>) -> String {
    // A rule that stops only the processes it lists blocks nobody else's
    // reading: the exceptions and their warnings are not part of it.
    let blocks_reading = rule.filter(|rule| {
        !rule.audit
            && !rule.refuse_listed
            && rule.operations.iter().any(|op| op == Operation::Read.key())
    });
    // How to write exceptions, and what they trust.
    let allowed = muster_i18n::text(k::file_guard::ALLOWED_HINT);
    // What a block rule that protects reading also blocks, and why
    // (`muster_fileguard::READ_GUARDS`). A nullfs mount is read-only, so
    // nothing is moved into the mount itself: the guards keep a protected file
    // from being moved or linked into a folder that a mount shows elsewhere,
    // and such a folder from being moved into the protected tree.
    let read_guards = muster_i18n::text(k::file_guard::READ_GUARDS_HINT);
    match blocks_reading {
        None => allowed.into(),
        Some(rule) if muster_fileguard::within(&rule.path, "/Volumes") => {
            sentences(&[allowed, read_guards])
        }
        // Why a block rule that protects reading files on the startup disk
        // needs the backup programs exempt (it refuses mounting the disk's
        // snapshots), what not to do instead, and what exempting a mounter
        // exposes: what it mounts is not followed.
        Some(_) => sentences(&[
            allowed,
            read_guards,
            muster_i18n::text(k::file_guard::SNAPSHOT_HINT),
        ]),
    }
}

fn field_key(field: Field) -> &'static str {
    match field {
        Field::Set | Field::Id => "",
        Field::Path => "path",
        Field::Operations => "operations",
        Field::Allowed => "allowed",
        Field::Note => "note",
    }
}

fn label(op: Operation) -> &'static str {
    match op {
        Operation::Read => muster_i18n::text(k::file_guard::OP_READ),
        Operation::Write => muster_i18n::text(k::file_guard::OP_WRITE),
        Operation::Truncate => muster_i18n::text(k::file_guard::OP_TRUNCATE),
        Operation::Create => muster_i18n::text(k::file_guard::OP_CREATE),
        Operation::Delete => muster_i18n::text(k::file_guard::OP_DELETE),
        Operation::Rename => muster_i18n::text(k::file_guard::OP_RENAME),
        Operation::Link => muster_i18n::text(k::file_guard::OP_LINK),
        Operation::Clone => muster_i18n::text(k::file_guard::OP_CLONE),
        Operation::Exchange => muster_i18n::text(k::file_guard::OP_EXCHANGE),
        Operation::Extattr => muster_i18n::text(k::file_guard::OP_EXTATTR),
        Operation::Acl => muster_i18n::text(k::file_guard::OP_ACL),
        Operation::Mode => muster_i18n::text(k::file_guard::OP_MODE),
        Operation::Owner => muster_i18n::text(k::file_guard::OP_OWNER),
        Operation::Flags => muster_i18n::text(k::file_guard::OP_FLAGS),
        Operation::Mount => muster_i18n::text(k::file_guard::OP_MOUNT),
        Operation::Chroot => muster_i18n::text(k::file_guard::OP_CHROOT),
    }
}

fn rule_view(rule: &Rule) -> app::FileGuardRuleView {
    let scope = match rule.scope {
        Scope::Subtree => muster_i18n::text(k::file_guard::SCOPE_SUBTREE),
        Scope::Exact => muster_i18n::text(k::file_guard::SCOPE_EXACT),
    };
    let mode = match rule.mode {
        Mode::Block => muster_i18n::text(k::file_guard::MODE_BLOCK),
        Mode::Audit => muster_i18n::text(k::file_guard::MODE_AUDIT),
    };
    let operations = if rule.operations.len() == Operation::ALL.len() {
        t!(file_guard::ALL_OPERATIONS)
    } else if rule.operations.len() == Operation::ALL.len() - 1
        && !rule.operations.contains(&Operation::Read)
    {
        t!(file_guard::ALL_CHANGES)
    } else {
        rule.operations
            .iter()
            .map(|op| label(*op))
            .collect::<Vec<_>>()
            .join(list_separator())
    };
    let exceptions = rule.allowed.len() + usize::from(rule.allow_platform_binaries);
    let mut summary = format!("{scope} · {mode} · {operations}");
    match &rule.refused {
        Some(refused) if refused.is_empty() => {
            summary.push_str(&format!(" · {}", t!(file_guard::REFUSES_NOBODY)));
        }
        Some(refused) => {
            let listed = t!(file_guard::REFUSES_COUNT, count = refused.len());
            summary.push_str(&format!(" · {listed}"));
        }
        None if exceptions > 0 => {
            let exceptions = t!(file_guard::EXCEPTIONS, count = exceptions);
            summary.push_str(&format!(" · {exceptions}"));
        }
        None => {}
    }
    app::FileGuardRuleView {
        id: rule.id.clone(),
        path: rule.path.clone(),
        subtree: rule.scope == Scope::Subtree,
        operations: rule.operations.iter().map(|op| op.key().into()).collect(),
        audit: rule.mode == Mode::Audit,
        allowed: rule.allowed.iter().map(ToString::to_string).collect(),
        allow_platform_binaries: rule.allow_platform_binaries,
        summary,
        note: rule.note.clone(),
        refuse_listed: rule.refused.is_some(),
        refused: rule
            .refused
            .iter()
            .flatten()
            .map(ToString::to_string)
            .collect(),
    }
}

/// A new rule stops only the processes it will list, team IDs first, in
/// everything they do there, reading included (ADR 0522).
fn new_rule_view() -> app::FileGuardRuleView {
    app::FileGuardRuleView {
        subtree: true,
        operations: Operation::ALL
            .into_iter()
            .map(|op| op.key().into())
            .collect(),
        refuse_listed: true,
        ..Default::default()
    }
}

/// The default policy on this Mac: a rule for each of
/// [`DEFAULT_PATHS`], resolved as a typed path is, listing nobody yet. A
/// path this Mac cannot hold a rule for is left out.
fn default_rules(resolve: &dyn Fn(&str) -> Resolved) -> Vec<Rule> {
    let rules = DEFAULT_PATHS
        .iter()
        .map(|path| {
            let id = path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .trim_start_matches('.');
            Rule::default_for(id.to_string(), resolve(path).path)
        })
        .filter_map(|rule| rule.normalize().ok())
        .collect();
    RuleSet::new(0, rules)
        .normalize()
        .map(|set| set.rules)
        .unwrap_or_default()
}

/// One process the editor lists: as `Allowed` writes it, `path:` resolved
/// as the rule's path is, or a bare team ID.
fn listed_process(line: &str, resolve: &dyn Fn(&str) -> Resolved) -> Result<Allowed, RuleError> {
    match line.split_once(':') {
        Some((kind, path)) if kind.eq_ignore_ascii_case("path") => {
            format!("path:{}", resolve(path).path).parse()
        }
        None if line.len() == 10 && line.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            format!("team:{line}").parse()
        }
        _ => line.parse(),
    }
}

/// The editor's fields as a rule; validity is decided by muster-fileguard,
/// and what only this Mac's disk can tell here.
fn to_rule(
    typed: &app::FileGuardRuleView,
    id: String,
    resolve: &dyn Fn(&str) -> Resolved,
) -> Result<Rule, RuleError> {
    let mut operations = Vec::new();
    for key in &typed.operations {
        operations.push(Operation::from_key(key).ok_or_else(|| RuleError {
            field: Field::Operations,
            message: t!(file_guard::UNKNOWN_OPERATION, key = key),
        })?);
    }
    let listed = |lines: &[String]| -> Result<Vec<Allowed>, RuleError> {
        lines
            .iter()
            .flat_map(|l| l.lines())
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| listed_process(line, resolve))
            .collect()
    };
    // The list the editor's choice shows; the other is not part of the rule.
    let (allowed, allow_platform_binaries, refused) = if typed.refuse_listed {
        (Vec::new(), false, Some(listed(&typed.refused)?))
    } else {
        (listed(&typed.allowed)?, typed.allow_platform_binaries, None)
    };
    let resolved = resolve(&typed.path);
    let rule = Rule {
        id,
        path: resolved.path,
        scope: if typed.subtree {
            Scope::Subtree
        } else {
            Scope::Exact
        },
        operations,
        mode: if typed.audit {
            Mode::Audit
        } else {
            Mode::Block
        },
        allowed,
        allow_platform_binaries,
        refused,
        note: typed.note.trim().to_string(),
    }
    .normalize()?;
    let refuse = |message: String| {
        Err(RuleError {
            field: Field::Path,
            message,
        })
    };
    if resolved.dangling {
        return refuse(t!(file_guard::DANGLING_LINK, path = rule.path));
    }
    if !resolved.parent_exists {
        return refuse(t!(file_guard::MISSING_FOLDER, path = rule.path));
    }
    if rule.mode == Mode::Block && !resolved.startup_volume {
        return refuse(t!(file_guard::NOT_STARTUP_DISK, path = rule.path));
    }
    if rule.mode == Mode::Block
        && rule.scope == Scope::Subtree
        && let Some(mount) = resolved.volumes_inside.first()
    {
        return refuse(t!(
            file_guard::VOLUME_INSIDE,
            mount = mount,
            path = rule.path
        ));
    }
    Ok(rule)
}

/// A typed path as the kernel will report it, and what the disk says
/// about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub path: String,
    /// The directory holding the path exists, so at most its own name is
    /// still missing. The extension's watch list covers every spelling of
    /// that name the file system treats as the same, not of a directory
    /// above it that does not exist yet.
    pub parent_exists: bool,
    /// The path is on the startup disk (the system or its Data volume),
    /// which cannot be unmounted and mounted somewhere else.
    pub startup_volume: bool,
    /// The path, or a folder above it, is a symbolic link that leads nowhere
    /// (or cannot be followed). Its name exists, so it is not a name still
    /// to be created; once its target appears, the kernel reports the
    /// target's path, which a rule on the link's path would not cover.
    pub dangling: bool,
    /// Mount points of other volumes below the path. Such a volume can be
    /// unmounted and mounted somewhere else, out of a block rule's reach.
    pub volumes_inside: Vec<String>,
}

/// The real path the kernel will report for a typed one: `~` expanded, the
/// longest existing part through realpath (symlinks such as /tmp, and the
/// on-disk case), the rest as typed. Anything else is left for validation
/// to report.
pub fn resolve_path(text: &str) -> Resolved {
    let text = text.trim();
    let expanded = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => match std::env::var("HOME") {
            Ok(home) => format!("{home}{rest}"),
            Err(_) => text.to_string(),
        },
        _ => text.to_string(),
    };
    let as_typed = |path: String| Resolved {
        path,
        parent_exists: true,
        startup_volume: true,
        dangling: false,
        volumes_inside: Vec::new(),
    };
    if !expanded.starts_with('/') {
        return as_typed(expanded);
    }
    let mut existing = Path::new(&expanded);
    let mut rest = Vec::new();
    let mut dangling = false;
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            let startup_volume = on_startup_volume(&real);
            let mut out = real;
            for name in rest.iter().rev() {
                out.push(name);
            }
            let path = out.to_string_lossy().into_owned();
            // Nothing can be mounted below a name that does not exist yet.
            let volumes_inside = if rest.is_empty() {
                volumes_below(&path)
            } else {
                Vec::new()
            };
            return Resolved {
                path,
                parent_exists: rest.len() <= 1,
                startup_volume,
                dangling,
                volumes_inside,
            };
        }
        // The name is there but realpath cannot follow it: a symbolic link
        // to nowhere, or a loop.
        dangling |= std::fs::symlink_metadata(existing).is_ok();
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return as_typed(expanded),
        }
    }
}

/// The existing path `real` is on the volume of `/` or of macOS's Data
/// volume (where /Users, /Applications and /Library live).
#[cfg(unix)]
fn on_startup_volume(real: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(device) = std::fs::metadata(real).map(|m| m.dev()) else {
        return true;
    };
    ["/", "/System/Volumes/Data"]
        .iter()
        .any(|root| std::fs::metadata(root).is_ok_and(|m| m.dev() == device))
}

#[cfg(not(unix))]
fn on_startup_volume(_: &Path) -> bool {
    true
}

/// The mount points strictly below the existing real `path`. A mount point
/// on the Data volume may be reported under /System/Volumes/Data; it is
/// also compared under its firmlinked name (/Users/example/…).
fn volumes_below(path: &str) -> Vec<String> {
    mount_points()
        .into_iter()
        .filter(|mount| {
            let firmlinked = mount
                .strip_prefix("/System/Volumes/Data")
                .filter(|rest| rest.starts_with('/'));
            [Some(mount.as_str()), firmlinked]
                .into_iter()
                .flatten()
                .any(|m| muster_fileguard::within(m, path) && !muster_fileguard::within(path, m))
        })
        .collect()
}

/// Every mounted volume's mount point (getfsstat). Empty if the kernel
/// will not say, which leaves the extension's refusal of mounts as the
/// only guard. The kernel names each one relative to the root of the
/// process that mounted it, so a volume mounted from inside a chroot made
/// before the extension started or before the rule existed shows under a
/// shorter name and may be missed here (ADR 0378).
#[cfg(target_os = "macos")]
fn mount_points() -> Vec<String> {
    // SAFETY: with a null buffer getfsstat only counts the mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for a few volumes mounted between the two calls.
    let mut buf: Vec<libc::statfs> = Vec::with_capacity(count + 8);
    let bytes = libc::c_int::try_from(buf.capacity() * std::mem::size_of::<libc::statfs>())
        .unwrap_or(libc::c_int::MAX);
    // SAFETY: the buffer has room for `bytes` bytes; getfsstat writes whole
    // entries into it and returns how many.
    let filled = unsafe { libc::getfsstat(buf.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    let Ok(filled) = usize::try_from(filled) else {
        return Vec::new();
    };
    // SAFETY: the kernel initialized the first `filled` entries.
    unsafe { buf.set_len(filled.min(buf.capacity())) };
    buf.iter()
        .filter_map(|fs| {
            let name: Vec<u8> = fs.f_mntonname.iter().map(|c| *c as u8).collect();
            let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?;
            Some(name.to_string_lossy().into_owned())
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn mount_points() -> Vec<String> {
    Vec::new()
}

fn ago(now_ms: u64, then_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(then_ms) / 1000;
    match seconds {
        0..60 => t!(file_guard::JUST_NOW),
        60..3600 => t!(file_guard::MINUTES_AGO, minutes = seconds / 60),
        3600..86_400 => t!(file_guard::HOURS_AGO, hours = seconds / 3600),
        _ => t!(file_guard::DAYS_AGO, days = seconds / 86_400),
    }
}

// --------------------------------------------------------- reducer glue

fn available(state: &State) -> bool {
    cfg!(target_os = "macos") && !state.embedded
}

pub(super) fn intent(state: &mut State, ctx: &Ctx, action: app::FileGuardAction) {
    if !available(state) {
        return;
    }
    let request = state.file_guard.intent(&action, &resolve_path);
    perform(state, ctx, request);
}

pub(super) fn effect_result(state: &mut State, ctx: &Ctx, step: Step, result: app::EffectResult) {
    let request = state.file_guard.effect_result(step, &result);
    perform(state, ctx, request);
}

pub(super) fn poll(state: &mut State, ctx: &Ctx) {
    state.file_guard.poll_pending = false;
    let request = state.file_guard.poll();
    perform(state, ctx, request);
}

fn perform(state: &mut State, ctx: &Ctx, request: Option<Request>) {
    match request {
        Some(Request::Effect(step, rules)) => {
            effect(
                state,
                ctx,
                EffectKind::FileGuard(step),
                app::effect::Ef::FileGuard(app::FileGuardEffect {
                    action: step.action() as i32,
                    rules,
                }),
            );
        }
        Some(Request::OpenUrl(url)) => {
            effect(
                state,
                ctx,
                EffectKind::Other,
                app::effect::Ef::OpenUrl(app::OpenUrl { url }),
            );
        }
        Some(Request::AccessProfile(profile)) => {
            // Downloads, where an administrator looks for a file to upload.
            let folder = std::env::var_os("HOME")
                .map(|home| Path::new(&home).join("Downloads"))
                .filter(|folder| folder.is_dir())
                .unwrap_or_else(std::env::temp_dir);
            let path = folder.join(ACCESS_PROFILE_FILE);
            match write_profile(&path, &profile) {
                // Shown, not opened: System Settings would only refuse it.
                Ok(()) => {
                    state.file_guard.access_profile_saved(&path);
                    effect(
                        state,
                        ctx,
                        EffectKind::Other,
                        app::effect::Ef::OpenUrl(app::OpenUrl {
                            url: file_url(&folder),
                        }),
                    );
                }
                Err(error) => state.file_guard.access_profile_failed(&error.to_string()),
            }
        }
        Some(Request::Profile(profile)) => {
            let path = std::env::temp_dir().join(PROFILE_FILE);
            match write_profile(&path, &profile) {
                // Opening the file hands it to System Settings, which keeps
                // it under Device Management for the user to install.
                Ok(()) => {
                    for url in [file_url(&path), DEVICE_MANAGEMENT_URL.to_string()] {
                        effect(
                            state,
                            ctx,
                            EffectKind::Other,
                            app::effect::Ef::OpenUrl(app::OpenUrl { url }),
                        );
                    }
                }
                Err(error) => {
                    state.file_guard.profile_failed(&error.to_string());
                }
            }
        }
        None => {}
    }
    if state.file_guard.wants_poll() && !state.file_guard.poll_pending {
        state.file_guard.poll_pending = true;
        spawn(ctx, async {
            tokio::time::sleep(POLL_INTERVAL).await;
            Msg::FileGuardPoll
        });
    }
}

/// Replaces the file atomically, readable by its owner alone: the rules
/// name protected paths.
fn write_profile(path: &Path, profile: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;
    let temporary = path.with_extension("mobileconfig.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(profile)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)
}

/// A `file://` URL for an absolute path, its bytes percent-encoded where a
/// URL path cannot carry them.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                url.push(byte as char)
            }
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

pub(crate) fn view(state: &State) -> Option<app::FileGuardView> {
    if !available(state) {
        return None;
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    Some(state.file_guard.view(now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::file_guard_facts::Installed;
    use muster_i18n::Key;

    fn act(action: Action) -> app::FileGuardAction {
        app::FileGuardAction {
            action: action as i32,
            ..Default::default()
        }
    }

    /// A path as typed, in an existing folder on the startup disk.
    fn same(path: &str) -> Resolved {
        Resolved {
            path: path.trim().to_string(),
            parent_exists: true,
            startup_volume: true,
            dangling: false,
            volumes_inside: Vec::new(),
        }
    }

    fn answer(ok: bool, facts: app::FileGuardFacts) -> app::EffectResult {
        app::EffectResult {
            ok,
            data: facts.encode_to_vec(),
            ..Default::default()
        }
    }

    fn installed(enabled: bool, awaiting: bool) -> Installed {
        Installed {
            version: "170".into(),
            enabled,
            awaiting_approval: awaiting,
            uninstalling: false,
        }
    }

    /// The extension answering the account that manages its rules.
    fn running(client: ClientState, rules: Vec<Rule>) -> app::FileGuardFacts {
        let mut status = ExtensionStatus::new(client, RuleSet::new(4, rules));
        status.editable = true;
        app::FileGuardFacts {
            embedded: true,
            bundle_version: "170".into(),
            properties_known: true,
            installed: vec![installed(true, false)],
            reachable: true,
            status: status.to_json(),
            os_major: 15,
            ..Default::default()
        }
    }

    fn with_status(
        mut facts: app::FileGuardFacts,
        change: impl FnOnce(&mut ExtensionStatus),
    ) -> app::FileGuardFacts {
        let mut status = ExtensionStatus::parse(&facts.status).unwrap();
        change(&mut status);
        facts.status = status.to_json();
        facts
    }

    fn stored_rule() -> Rule {
        Rule {
            id: "r1".into(),
            path: "/Users/example/Contracts".into(),
            scope: Scope::Subtree,
            operations: vec![Operation::Write, Operation::Delete],
            mode: Mode::Block,
            allowed: vec!["team:ABCDE12345".parse().unwrap()],
            allow_platform_binaries: false,
            refused: None,
            note: String::new(),
        }
    }

    /// `~` is the example account's home; anything else as typed.
    fn home(path: &str) -> Resolved {
        same(&path.trim().replacen('~', "/Users/example", 1))
    }

    /// A signed build whose extension is not installed.
    fn not_installed() -> app::FileGuardFacts {
        app::FileGuardFacts {
            embedded: true,
            bundle_version: "170".into(),
            properties_known: true,
            team: "ABCDE12345".into(),
            ..Default::default()
        }
    }

    fn edit(guard: &mut FileGuard, rule_id: &str, resolve: &dyn Fn(&str) -> Resolved) {
        guard.intent(
            &app::FileGuardAction {
                action: Action::Edit as i32,
                rule_id: rule_id.into(),
                ..Default::default()
            },
            resolve,
        );
    }

    fn save_rule(
        guard: &mut FileGuard,
        typed: app::FileGuardRuleView,
        resolve: &dyn Fn(&str) -> Resolved,
    ) {
        guard.intent(
            &app::FileGuardAction {
                action: Action::SaveRule as i32,
                rule: Some(typed),
                ..Default::default()
            },
            resolve,
        );
    }

    /// Before the extension, the default policy is the draft; once a
    /// process is listed it leaves as a profile, and the extension starts
    /// under it (ADR 0522).
    #[test]
    fn the_default_policy_installs_as_a_profile_before_the_extension() {
        let mut guard = FileGuard::default();
        guard.intent(&act(Action::Refresh), &home);
        guard.effect_result(Step::Status, &answer(true, not_installed()));
        let view = guard.view(0);
        assert_eq!(view.state, Phase::NotInstalled as i32);
        assert!(view.shows_rules && view.can_edit && !view.can_apply && !view.dirty);
        let paths: Vec<&str> = view.rules.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/Users/example/.claude", "/Users/example/.codex"]);
        assert!(
            view.rules
                .iter()
                .all(|r| r.refuse_listed && r.refused.is_empty())
        );
        assert!(
            view.rules[0]
                .summary
                .contains(&t!(file_guard::REFUSES_NOBODY))
        );
        // Nothing to force until a process is listed.
        assert!(!view.can_install_profile);
        assert_eq!(guard.intent(&act(Action::InstallProfile), &home), None);

        // A bare team ID is a team.
        edit(&mut guard, "claude", &home);
        let mut typed = guard.view(0).editor.expect("the editor");
        typed.refused = vec!["abcde12345".into()];
        save_rule(&mut guard, typed, &home);
        let view = guard.view(0);
        assert!(view.editor.is_none(), "{}", view.editor_error);
        assert_eq!(view.rules[0].refused, ["team:ABCDE12345"]);
        assert!(view.dirty && view.can_install_profile && !view.can_apply);

        let Some(Request::Profile(profile)) = guard.intent(&act(Action::InstallProfile), &home)
        else {
            panic!("no profile");
        };
        assert!(
            String::from_utf8(profile)
                .unwrap()
                .contains("team:ABCDE12345")
        );
        assert_eq!(guard.view(0).message, t!(file_guard::PROFILE_OPENED_FIRST));

        // The extension starts with the profile's rules in force.
        let forced = with_status(running(ClientState::Running, guard.draft.clone()), |s| {
            s.managed = true;
        });
        guard.effect_result(Step::Status, &answer(true, forced));
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Active as i32);
        assert!(!view.dirty);
        assert_eq!(view.message, t!(file_guard::RULES_APPLIED));
        assert_eq!(view.install_profile_label, t!(file_guard::UPDATE_PROFILE));
    }

    #[test]
    fn an_extension_without_rules_shows_the_default_policy_unapplied() {
        let mut guard = FileGuard::default();
        guard.intent(&act(Action::Refresh), &home);
        let empty = running(ClientState::Running, Vec::new());
        guard.effect_result(Step::Status, &answer(true, empty.clone()));
        let view = guard.view(0);
        assert_eq!(view.rules.len(), 2);
        assert!(!view.dirty && !view.can_apply && !view.can_install_profile);
        // Rules in force replace it; removing them all is a change.
        let rules = running(ClientState::Running, vec![stored_rule()]);
        guard.effect_result(Step::Status, &answer(true, rules));
        assert_eq!(guard.view(0).rules.len(), 1);
        guard.intent(
            &app::FileGuardAction {
                action: Action::Remove as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &home,
        );
        let view = guard.view(0);
        assert!(view.rules.is_empty() && view.dirty && view.can_apply);
        guard.intent(&act(Action::Discard), &home);
        assert_eq!(guard.view(0).rules.len(), 1);
        // A profile that forces no rules is shown as it is.
        let forced = with_status(empty, |s| s.managed = true);
        guard.effect_result(Step::Status, &answer(true, forced));
        assert!(guard.view(0).rules.is_empty());
    }

    #[test]
    fn a_new_rule_lists_the_processes_it_stops() {
        let mut guard = refreshed(running(ClientState::Running, Vec::new()));
        edit(&mut guard, "", &same);
        let mut typed = guard.view(0).editor.expect("a new rule's editor");
        typed.path = "/Users/example/Secret".into();
        typed.refused = vec!["ZZZZZ99999\nsigning:ABCDE12345:com.example.agent".into()];
        // The other list is not part of a rule that stops only these.
        typed.allowed = vec!["team:ABCDE12345".into()];
        typed.allow_platform_binaries = true;
        save_rule(&mut guard, typed, &same);
        let view = guard.view(0);
        assert!(view.editor.is_none(), "{}", view.editor_error);
        let rule = view.rules.last().unwrap();
        assert_eq!(
            rule.refused,
            ["team:ZZZZZ99999", "signing:ABCDE12345:com.example.agent"]
        );
        assert!(rule.allowed.is_empty() && !rule.allow_platform_binaries);
        assert!(
            rule.summary
                .contains(&t!(file_guard::REFUSES_COUNT, count = 2))
        );
        assert!(rule.summary.contains(&t!(file_guard::ALL_OPERATIONS)));
        // It stops nobody else's reading: no Time Machine warning.
        assert_eq!(view.message, "");
        // Its hint is about the processes it lists.
        assert_eq!(view.refused_hint, t!(file_guard::REFUSED_HINT));
    }

    #[test]
    fn a_signed_build_saves_the_mdm_profile_for_its_team() {
        let mut guard = refreshed(not_installed());
        assert!(guard.view(0).can_export_access_profile);
        let Some(Request::AccessProfile(profile)) =
            guard.intent(&act(Action::ExportAccessProfile), &same)
        else {
            panic!("no access profile");
        };
        let profile = String::from_utf8(profile).unwrap();
        assert!(profile.contains(&muster_fileguard::extension_requirement("ABCDE12345")));
        assert!(profile.contains(muster_i18n::text(k::file_guard::ACCESS_PROFILE_NAME)));
        let mut unsigned = refreshed(app::FileGuardFacts {
            team: String::new(),
            ..not_installed()
        });
        assert!(!unsigned.view(0).can_export_access_profile);
        assert_eq!(
            unsigned.intent(&act(Action::ExportAccessProfile), &same),
            None
        );
    }

    /// Refresh, then the shell's status answer.
    fn refreshed(facts: app::FileGuardFacts) -> FileGuard {
        let mut guard = FileGuard::default();
        assert_eq!(
            guard.intent(&act(Action::Refresh), &same),
            Some(Request::Effect(Step::Status, Vec::new()))
        );
        assert!(guard.view(0).busy);
        assert_eq!(
            guard.effect_result(Step::Status, &answer(true, facts)),
            None
        );
        guard
    }

    /// The draft leaves as a profile that forces it; the page waits for
    /// the extension to report it forced and then offers only a newer
    /// profile (ADR 0501).
    #[test]
    fn the_draft_installs_as_a_profile_the_extension_then_forces() {
        let mut guard = refreshed(running(ClientState::Running, Vec::new()));
        // Nothing to force yet.
        assert!(!guard.view(0).can_install_profile);
        assert_eq!(guard.intent(&act(Action::InstallProfile), &same), None);

        let mut guard = refreshed(running(ClientState::Running, vec![stored_rule()]));
        let view = guard.view(0);
        assert!(view.can_install_profile);
        assert_eq!(view.install_profile_label, t!(file_guard::INSTALL_PROFILE));
        let Some(Request::Profile(profile)) = guard.intent(&act(Action::InstallProfile), &same)
        else {
            panic!("no profile");
        };
        let profile = String::from_utf8(profile).unwrap();
        assert!(profile.contains("<key>FileAccessPolicy</key>"));
        assert!(profile.contains("/Users/example/Contracts"));
        assert_eq!(guard.view(0).message, t!(file_guard::PROFILE_OPENED));
        // Waiting for the extension to read it, though the page is active.
        assert!(guard.wants_poll());

        let forced = with_status(running(ClientState::Running, vec![stored_rule()]), |s| {
            s.managed = true;
        });
        guard.effect_result(Step::Status, &answer(true, forced));
        assert!(!guard.wants_poll());
        let view = guard.view(0);
        assert_eq!(view.message, t!(file_guard::RULES_APPLIED));
        assert!(view.detail.contains(&t!(file_guard::MANAGED)));
        assert_eq!(view.install_profile_label, t!(file_guard::UPDATE_PROFILE));
        assert!(view.can_edit && view.can_install_profile);

        // A change to forced rules goes out as a newer profile, never an apply.
        guard.intent(
            &app::FileGuardAction {
                action: Action::Remove as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &same,
        );
        assert!(guard.view(0).dirty);
        assert!(!guard.view(0).can_apply);
        assert_eq!(guard.intent(&act(Action::Apply), &same), None);
    }

    #[test]
    fn a_refused_policy_is_named_on_the_page() {
        let facts = with_status(running(ClientState::Running, vec![stored_rule()]), |s| {
            s.policy_error = "描述文件中的规则无效".into();
        });
        let guard = refreshed(facts);
        assert!(guard.view(0).detail.contains(&t!(
            file_guard::POLICY_REFUSED,
            error = "描述文件中的规则无效"
        )));
    }

    #[test]
    fn a_profile_url_names_the_file() {
        assert_eq!(
            file_url(Path::new(
                "/var/folders/x y/T/Muster File Access Policy.mobileconfig"
            )),
            "file:///var/folders/x%20y/T/Muster%20File%20Access%20Policy.mobileconfig"
        );
    }

    #[test]
    fn a_build_without_the_extension_says_so_and_offers_nothing() {
        let guard = refreshed(app::FileGuardFacts::default());
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Unavailable as i32);
        assert!(!view.can_install && !view.can_uninstall && !view.can_edit);
        assert!(!guard.wants_poll());
    }

    #[test]
    fn installing_waits_for_approval_then_full_disk_access_then_runs() {
        let mut guard = refreshed(app::FileGuardFacts {
            embedded: true,
            bundle_version: "170".into(),
            properties_known: true,
            ..Default::default()
        });
        let view = guard.view(0);
        assert_eq!(view.state, Phase::NotInstalled as i32);
        assert!(view.can_install && !view.can_uninstall);
        assert_eq!(view.install_label, t!(file_guard::INSTALL_EXTENSION));

        assert_eq!(
            guard.intent(&act(Action::Install), &same),
            Some(Request::Effect(Step::Activate, Vec::new()))
        );
        // A second press while the request runs does nothing.
        assert_eq!(guard.intent(&act(Action::Install), &same), None);
        let needs_approval = app::FileGuardFacts {
            outcome: Outcome::NeedsApproval as i32,
            ..Default::default()
        };
        assert_eq!(
            guard.effect_result(Step::Activate, &answer(true, needs_approval)),
            Some(Request::Effect(Step::Status, Vec::new()))
        );
        guard.effect_result(
            Step::Status,
            &answer(
                true,
                app::FileGuardFacts {
                    embedded: true,
                    bundle_version: "170".into(),
                    properties_known: true,
                    installed: vec![installed(false, true)],
                    os_major: 15,
                    ..Default::default()
                },
            ),
        );
        let view = guard.view(0);
        assert_eq!(view.state, Phase::AwaitingApproval as i32);
        assert_eq!(view.settings_label, t!(file_guard::OPEN_SETTINGS));
        assert!(view.can_uninstall);
        assert!(guard.wants_poll());
        assert_eq!(
            guard.intent(&act(Action::OpenSettings), &same),
            Some(Request::OpenUrl(
                "x-apple.systempreferences:com.apple.LoginItems-Settings.extension".into()
            ))
        );

        assert_eq!(
            guard.poll(),
            Some(Request::Effect(Step::Status, Vec::new()))
        );
        guard.effect_result(
            Step::Status,
            &answer(true, running(ClientState::NotPermitted, Vec::new())),
        );
        let view = guard.view(0);
        assert_eq!(view.state, Phase::NeedsFullDiskAccess as i32);
        assert!(!view.can_edit);
        assert_eq!(
            guard.intent(&act(Action::OpenSettings), &same),
            Some(Request::OpenUrl(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles".into()
            ))
        );

        guard.poll();
        guard.effect_result(
            Step::Status,
            &answer(true, running(ClientState::Running, vec![stored_rule()])),
        );
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Active as i32);
        assert_eq!(view.status, t!(file_guard::ACTIVE_RULES, rules = 1));
        assert!(view.can_edit && !view.can_install && view.can_uninstall);
        assert!(!guard.wants_poll());
        assert_eq!(view.rules.len(), 1);
        assert_eq!(view.rules[0].allowed, ["team:ABCDE12345"]);
        assert_eq!(
            view.rules[0].summary,
            format!(
                "{} · {} · {}{}{} · {}",
                t!(file_guard::SCOPE_SUBTREE),
                t!(file_guard::MODE_BLOCK),
                t!(file_guard::OP_WRITE),
                list_separator(),
                t!(file_guard::OP_DELETE),
                t!(file_guard::EXCEPTIONS, count = 1)
            )
        );
    }

    #[test]
    fn an_older_enabled_extension_can_be_updated() {
        let mut facts = running(ClientState::Running, Vec::new());
        facts.installed[0].version = "160".into();
        let guard = refreshed(facts);
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Active as i32);
        assert!(view.can_install);
        assert_eq!(view.install_label, t!(file_guard::UPDATE_EXTENSION));
        assert!(view.detail.contains(&t!(file_guard::VERSION_DIFFERS)));
    }

    #[test]
    fn a_refused_activation_is_reported_with_the_system_error() {
        let mut guard = refreshed(app::FileGuardFacts {
            embedded: true,
            bundle_version: "170".into(),
            properties_known: true,
            ..Default::default()
        });
        guard.intent(&act(Action::Install), &same);
        let refused = app::EffectResult {
            ok: false,
            error: "App is not in /Applications".into(),
            data: app::FileGuardFacts {
                outcome: Outcome::Failed as i32,
                error_code: 3,
                ..Default::default()
            }
            .encode_to_vec(),
            ..Default::default()
        };
        guard.effect_result(Step::Activate, &refused);
        guard.effect_result(
            Step::Status,
            &answer(
                true,
                app::FileGuardFacts {
                    embedded: true,
                    bundle_version: "170".into(),
                    properties_known: true,
                    ..Default::default()
                },
            ),
        );
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Error as i32);
        assert_eq!(view.detail, "App is not in /Applications");
        assert!(view.message.contains("App is not in /Applications"));
        assert!(view.can_install);
        // Nothing runs to ask: the draft is still the page's own.
        assert!(view.shows_rules && view.can_edit && !view.can_apply);
    }

    #[test]
    fn the_exceptions_hint_warns_when_a_rule_stops_snapshot_backups() {
        let warns = |hint: &str| {
            hint.contains(
                "signing:platform:com.apple.backupd and signing:platform:com.apple.backupd-helper",
            )
        };
        let mut stored = stored_rule();
        stored.operations = vec![Operation::Read];
        let mut guard = refreshed(running(ClientState::Running, vec![stored]));
        // No editor, or a new rule, which protects no reading.
        assert!(!warns(&guard.view(0).allowed_hint));
        guard.intent(&act(Action::Edit), &same);
        assert!(!warns(&guard.view(0).allowed_hint));
        guard.intent(
            &app::FileGuardAction {
                action: Action::Edit as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &same,
        );
        let hint = guard.view(0).allowed_hint;
        assert!(
            hint.starts_with(muster_i18n::text(k::file_guard::ALLOWED_HINT)),
            "{hint}"
        );
        assert!(warns(&hint), "{hint}");
        // Not by allowing every Apple program, which reads for anyone.
        assert!(
            hint.contains("don't turn on “Allow Apple system programs” for this"),
            "{hint}"
        );
        // Other backup programs need their own helper that mounts the
        // snapshot, not a general-purpose mounter.
        assert!(
            hint.contains("their own helper that mounts the snapshot"),
            "{hint}"
        );
        assert!(
            hint.contains("don't exempt a general-purpose mounter such as /sbin/mount_apfs"),
            "{hint}"
        );
        assert!(!hint.contains("path:/sbin/mount_apfs"), "{hint}");
        // What exempting a program that mounts snapshots, or translocates
        // apps, exposes: what it mounts is not followed.
        assert!(hint.contains("a path no rule watches"), "{hint}");
        assert!(hint.contains("Full Disk Access"), "{hint}");
        assert!(hint.contains("browse backups"), "{hint}");
        assert!(hint.contains("com.apple.lsd"), "{hint}");
        assert!(hint.contains("own temporary folder"), "{hint}");
        assert!(hint.contains("com.apple.quarantine"), "{hint}");
        // Allowing Apple's programs lets anyone read, not only write.
        assert!(hint.contains("read or change protected files"), "{hint}");
        // And what blocking reading guards too.
        assert!(
            hint.contains(muster_i18n::text(k::file_guard::READ_GUARDS_HINT)),
            "{hint}"
        );
        // Only a block rule that protects reading on the startup disk.
        let rule = |path: &str, audit: bool, operation: &str| app::FileGuardRuleView {
            path: path.into(),
            audit,
            operations: vec![operation.into()],
            ..Default::default()
        };
        assert!(warns(&allowed_hint(Some(&rule(
            "/Users/example/Secret",
            false,
            "read"
        )))));
        assert!(warns(&allowed_hint(Some(&rule("~/Secret", false, "read")))));
        for quiet in [
            rule("/Users/example/Secret", true, "read"),
            rule("/Users/example/Secret", false, "write"),
            rule("/Volumes/Archive/Reports", false, "read"),
            rule("/volumes/archive", false, "read"),
        ] {
            assert!(!warns(&allowed_hint(Some(&quiet))), "{quiet:?}");
        }
        // Blocking reading on another volume still guards moves into mounts.
        assert_eq!(
            allowed_hint(Some(&rule("/Volumes/Archive/Reports", false, "read"))),
            sentences(&[
                muster_i18n::text(k::file_guard::ALLOWED_HINT),
                muster_i18n::text(k::file_guard::READ_GUARDS_HINT),
            ])
        );
        for plain in [
            rule("/Users/example/Secret", true, "read"),
            rule("/Users/example/Secret", false, "write"),
        ] {
            assert_eq!(allowed_hint(Some(&plain)), t!(file_guard::ALLOWED_HINT));
        }
    }

    #[test]
    fn rules_are_edited_validated_by_rust_and_applied_as_one_set() {
        let mut guard = refreshed(running(ClientState::Running, vec![stored_rule()]));
        assert_eq!(guard.intent(&act(Action::Edit), &same), None);
        let editor = guard.view(0).editor.expect("a new rule's editor");
        assert!(editor.subtree);
        // A new rule stops only the processes it lists, in everything they
        // do there (ADR 0522).
        assert!(editor.refuse_listed);
        assert_eq!(editor.operations.len(), Operation::ALL.len());

        // Invalid: the root, and an allowed process Rust cannot parse.
        let mut typed = app::FileGuardRuleView {
            path: "/".into(),
            operations: vec!["write".into()],
            allowed: vec!["com.example.tool".into()],
            refuse_listed: false,
            ..editor
        };
        let save = |rule: &app::FileGuardRuleView| app::FileGuardAction {
            action: Action::SaveRule as i32,
            rule: Some(rule.clone()),
            ..Default::default()
        };
        guard.intent(&save(&typed), &same);
        let view = guard.view(0);
        assert_eq!(view.editor_field, "allowed");
        assert!(view.editor.is_some());
        assert!(!view.can_apply);
        typed.allowed = vec!["team:abcde12345\n\nsigning:platform:com.apple.mds".into()];
        guard.intent(&save(&typed), &same);
        assert_eq!(guard.view(0).editor_field, "path");
        // A duplicate of the stored rule's path and scope.
        typed.path = "/Users/example/Contracts".into();
        typed.subtree = true;
        guard.intent(&save(&typed), &same);
        assert_eq!(guard.view(0).editor_field, "path");
        typed.path = "  ~/Notes  ".into();
        let home = |p: &str| same(&p.replace('~', "/Users/example"));
        guard.intent(&save(&typed), &home);
        let view = guard.view(0);
        assert!(view.editor.is_none());
        assert!(view.dirty && view.can_apply);
        assert_eq!(view.rules[1].id, "r2");
        assert_eq!(view.rules[1].path, "/Users/example/Notes");
        assert_eq!(
            view.rules[1].allowed,
            ["team:ABCDE12345", "signing:platform:com.apple.mds"]
        );

        // Edit the stored rule into audit mode, then remove nothing unknown.
        guard.intent(
            &app::FileGuardAction {
                action: Action::Edit as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &same,
        );
        let mut first = guard.view(0).editor.unwrap();
        assert_eq!(first.id, "r1");
        first.audit = true;
        guard.intent(&save(&first), &same);
        assert!(guard.view(0).rules[0].audit);

        let Some(Request::Effect(Step::Apply, bytes)) = guard.intent(&act(Action::Apply), &same)
        else {
            panic!("apply")
        };
        let sent = RuleSet::parse(&bytes).unwrap();
        assert_eq!(sent.revision, 5);
        assert_eq!(sent.rules.len(), 2);
        assert_eq!(sent.rules[0].mode, Mode::Audit);
        assert!(!guard.view(0).can_edit);

        let applied = app::FileGuardFacts {
            applied: true,
            ..Default::default()
        };
        assert_eq!(
            guard.effect_result(Step::Apply, &answer(true, applied)),
            Some(Request::Effect(Step::Status, Vec::new()))
        );
        assert!(!guard.view(0).dirty);
        assert_eq!(guard.view(0).message, t!(file_guard::RULES_APPLIED));
    }

    #[test]
    fn a_rejected_apply_keeps_the_draft() {
        let mut guard = refreshed(running(ClientState::Running, vec![stored_rule()]));
        guard.intent(
            &app::FileGuardAction {
                action: Action::Remove as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &same,
        );
        assert!(guard.view(0).rules.is_empty() && guard.view(0).dirty);
        guard.intent(&act(Action::Apply), &same);
        let refused = app::EffectResult {
            ok: false,
            error: "cannot store rules".into(),
            ..Default::default()
        };
        guard.effect_result(Step::Apply, &refused);
        // The status that follows does not overwrite unsent edits.
        guard.effect_result(
            Step::Status,
            &answer(true, running(ClientState::Running, vec![stored_rule()])),
        );
        let view = guard.view(0);
        assert!(view.dirty && view.rules.is_empty());
        assert!(view.message.contains("cannot store rules"));
        guard.intent(&act(Action::Discard), &same);
        let view = guard.view(0);
        assert!(!view.dirty);
        assert_eq!(view.rules.len(), 1);
    }

    #[test]
    fn recent_records_are_shown_newest_first() {
        let mut facts = running(ClientState::Running, vec![stored_rule()]);
        let mut status = ExtensionStatus::parse(&facts.status).unwrap();
        for (i, decision) in [
            muster_fileguard::Decision::Audit,
            muster_fileguard::Decision::Deny,
        ]
        .into_iter()
        .enumerate()
        {
            status.events.push(muster_fileguard::EventRecord {
                unix_ms: 1_000_000 + i as u64 * 120_000,
                decision,
                operation: Operation::Delete,
                path: format!("/Users/example/Contracts/{i}"),
                process: "/bin/rm".into(),
                signing_id: "com.apple.rm".into(),
                team_id: String::new(),
                pid: 7,
                rule: "r1".into(),
            });
        }
        facts.status = status.to_json();
        let view = refreshed(facts).view(1_000_000 + 180_000);
        assert_eq!(view.events.len(), 2);
        assert!(view.events[0].denied);
        assert_eq!(
            view.events[0].time,
            t!(file_guard::MINUTES_AGO, minutes = 1)
        );
        assert_eq!(view.events[0].process, "/bin/rm (com.apple.rm)");
        assert_eq!(view.events[0].operation, t!(file_guard::OP_DELETE));
        assert_eq!(
            view.events[1].time,
            t!(file_guard::MINUTES_AGO, minutes = 3)
        );
    }

    #[test]
    #[cfg(unix)]
    fn typed_paths_resolve_to_real_paths() {
        let dir = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(real.join("Docs")).unwrap();
        let link = real.join("link");
        std::os::unix::fs::symlink(real.join("Docs"), &link).unwrap();
        let typed = format!("{}/link/new/file.txt", real.display());
        let deep = resolve_path(&typed);
        assert_eq!(deep.path, format!("{}/Docs/new/file.txt", real.display()));
        // Only the last component may be missing.
        assert!(!deep.parent_exists);
        let new = resolve_path(&format!("{}/link/new", real.display()));
        assert_eq!(new.path, format!("{}/Docs/new", real.display()));
        assert!(new.parent_exists);
        let existing = resolve_path(&format!("{}//Docs/", real.display()));
        assert_eq!(existing.path, format!("{}/Docs", real.display()));
        assert!(existing.parent_exists);
        assert_eq!(resolve_path("relative/x").path, "relative/x");
        // The root directory is on the startup volume by definition.
        assert!(resolve_path("/").startup_volume);
        assert!(!deep.dangling && !new.dangling && !existing.dangling);
    }

    #[test]
    #[cfg(unix)]
    fn a_symbolic_link_to_nowhere_is_not_a_name_still_to_be_created() {
        let dir = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(dir.path()).unwrap();
        let link = real.join("later");
        std::os::unix::fs::symlink(real.join("not-yet"), &link).unwrap();
        let typed = resolve_path(&link.to_string_lossy());
        assert!(typed.dangling);
        assert!(typed.parent_exists);
        assert!(resolve_path(&format!("{}/inside", link.display())).dangling);
        let looped = real.join("loop");
        std::os::unix::fs::symlink(&looped, &looped).unwrap();
        assert!(resolve_path(&looped.to_string_lossy()).dangling);
        // A plain missing name is still fine.
        assert!(!resolve_path(&real.join("missing").to_string_lossy()).dangling);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn volumes_mounted_below_a_path_are_found() {
        assert!(mount_points().iter().any(|m| m == "/"));
        let root = resolve_path("/");
        assert!(root.volumes_inside.iter().any(|m| m == "/dev"), "{root:?}");
        assert!(!root.volumes_inside.iter().any(|m| m == "/"));
        let volumes = resolve_path("/System/Volumes");
        assert!(
            volumes
                .volumes_inside
                .iter()
                .any(|m| m == "/System/Volumes/Data"),
            "{volumes:?}"
        );
        // A path that does not exist yet has nothing mounted below it.
        let dir = tempfile::tempdir().unwrap();
        assert!(
            resolve_path(&dir.path().join("new").to_string_lossy())
                .volumes_inside
                .is_empty()
        );
    }

    #[test]
    fn a_link_to_nowhere_or_a_volume_inside_a_blocked_folder_is_refused() {
        let mut guard = refreshed(running(ClientState::Running, Vec::new()));
        guard.intent(&act(Action::Edit), &same);
        let mut typed = app::FileGuardRuleView {
            path: "/Users/example/Vault".into(),
            ..guard.view(0).editor.unwrap()
        };
        let save = |rule: &app::FileGuardRuleView| app::FileGuardAction {
            action: Action::SaveRule as i32,
            rule: Some(rule.clone()),
            ..Default::default()
        };
        let dangling = |p: &str| Resolved {
            dangling: true,
            ..same(p)
        };
        guard.intent(&save(&typed), &dangling);
        let view = guard.view(0);
        assert_eq!(view.editor_field, "path");
        assert_eq!(
            view.editor_error,
            t!(file_guard::DANGLING_LINK, path = "/Users/example/Vault")
        );

        let mounted = |p: &str| Resolved {
            volumes_inside: vec!["/Users/example/Vault/Disk".into()],
            ..same(p)
        };
        guard.intent(&save(&typed), &mounted);
        let view = guard.view(0);
        assert_eq!(view.editor_field, "path");
        assert!(
            view.editor_error.contains("/Users/example/Vault/Disk"),
            "{}",
            view.editor_error
        );
        // Only this path, or recording only, does not depend on that volume.
        typed.subtree = false;
        guard.intent(&save(&typed), &mounted);
        assert!(guard.view(0).editor.is_none());
        guard.intent(&act(Action::Edit), &same);
        let typed = app::FileGuardRuleView {
            path: "/Users/example/Other".into(),
            audit: true,
            ..guard.view(0).editor.unwrap()
        };
        guard.intent(&save(&typed), &mounted);
        assert!(guard.view(0).editor.is_none());
        assert_eq!(guard.view(0).rules.len(), 2);
    }

    #[test]
    fn mounting_has_a_label_but_is_not_offered_as_an_operation() {
        let guard = refreshed(running(ClientState::Running, Vec::new()));
        let view = guard.view(0);
        assert!(
            view.operations
                .iter()
                .all(|op| op.key != "mount" && op.key != "chroot")
        );
        assert_eq!(label(Operation::Mount), t!(file_guard::OP_MOUNT));
        assert_eq!(label(Operation::Chroot), t!(file_guard::OP_CHROOT));
    }

    #[test]
    fn rules_need_an_existing_folder_and_block_only_on_the_startup_disk() {
        let mut guard = refreshed(running(ClientState::Running, Vec::new()));
        guard.intent(&act(Action::Edit), &same);
        let mut typed = app::FileGuardRuleView {
            path: "/Users/example/Vault/Keys".into(),
            ..guard.view(0).editor.unwrap()
        };
        let save = |rule: &app::FileGuardRuleView| app::FileGuardAction {
            action: Action::SaveRule as i32,
            rule: Some(rule.clone()),
            ..Default::default()
        };
        let missing = |p: &str| Resolved {
            parent_exists: false,
            ..same(p)
        };
        guard.intent(&save(&typed), &missing);
        let view = guard.view(0);
        assert_eq!(view.editor_field, "path");
        assert_eq!(
            view.editor_error,
            t!(
                file_guard::MISSING_FOLDER,
                path = "/Users/example/Vault/Keys"
            )
        );

        let removable = |p: &str| Resolved {
            startup_volume: false,
            ..same(p)
        };
        guard.intent(&save(&typed), &removable);
        assert_eq!(
            guard.view(0).editor_error,
            t!(
                file_guard::NOT_STARTUP_DISK,
                path = "/Users/example/Vault/Keys"
            )
        );
        // Recording only is still useful there.
        typed.audit = true;
        guard.intent(&save(&typed), &removable);
        let view = guard.view(0);
        assert!(view.editor.is_none());
        assert_eq!(view.rules.len(), 1);
    }

    #[test]
    fn another_account_sees_the_rules_but_cannot_change_them() {
        let facts = with_status(
            running(ClientState::Running, vec![stored_rule()]),
            |status| {
                status.editable = false;
                status.owner = Some(502);
            },
        );
        let mut guard = refreshed(facts);
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Active as i32);
        assert_eq!(view.rules.len(), 1);
        assert!(!view.can_edit && !view.can_apply);
        assert!(
            view.detail
                .contains(&t!(file_guard::OWNER_ACCOUNT, uid = 502)),
            "{}",
            view.detail
        );
        assert_eq!(guard.intent(&act(Action::Edit), &same), None);
        assert!(guard.view(0).editor.is_none());

        let nobody = with_status(running(ClientState::Running, Vec::new()), |status| {
            status.editable = false;
        });
        let view = refreshed(nobody).view(0);
        assert!(
            view.detail.contains(&t!(file_guard::ADMIN_ONLY)),
            "{}",
            view.detail
        );
    }

    #[test]
    fn a_process_root_the_rules_cannot_see_past_is_reported() {
        let notice = "进程 77 的根目录是 /Users/example/Secret/jail，在规则 r1 保护的位置或其上层；它装载的宗卷不会按规则检查，请结束它";
        let facts = with_status(
            running(ClientState::Running, vec![stored_rule()]),
            |status| status.roots_notice = notice.into(),
        );
        let view = refreshed(facts).view(0);
        assert!(
            view.detail.contains(&format!("{notice}。")),
            "{}",
            view.detail
        );
        let quiet = refreshed(running(ClientState::Running, vec![stored_rule()])).view(0);
        assert!(!quiet.detail.contains("根目录"), "{}", quiet.detail);
        // It names a process and a path: only for the managing account.
        let other = with_status(
            running(ClientState::Running, vec![stored_rule()]),
            |status| {
                status.roots_notice = notice.into();
                status.editable = false;
                status.owner = Some(502);
            },
        );
        let view = refreshed(other).view(0);
        assert!(!view.detail.contains("根目录"), "{}", view.detail);
    }

    /// A stored rule this build refuses is left out by the extension, which
    /// returns it to the managing account; the page says it is gone and
    /// what it was, so that it can be made again.
    #[test]
    fn a_stored_rule_left_out_is_reported_to_its_manager() {
        let shared = "/Users/Shared";
        let rule = Rule {
            id: "r2".into(),
            path: shared.into(),
            scope: Scope::Subtree,
            operations: vec![Operation::Write, Operation::Delete],
            mode: Mode::Block,
            allowed: vec!["team:ABCDE12345".parse().unwrap()],
            allow_platform_binaries: true,
            refused: None,
            note: "shared drafts".into(),
        };
        let dropped = vec![
            DroppedRule {
                rule: serde_json::to_value(&rule).unwrap(),
                reason: format!("{shared} 直接位于 /Users 下"),
            },
            DroppedRule {
                rule: serde_json::json!({"id": "r3", "path": "/Users/example/Notes", "operations": ["format"]}),
                reason: "unknown variant".into(),
            },
        ];
        let facts = with_status(
            running(ClientState::Running, vec![stored_rule()]),
            |status| status.dropped_rules = dropped.clone(),
        );
        let view = refreshed(facts.clone()).view(0);
        assert_eq!(view.state, Phase::Active as i32);
        let settings = t!(
            file_guard::DROPPED_SETTINGS,
            scope = t!(file_guard::SCOPE_SUBTREE),
            mode = t!(file_guard::MODE_BLOCK),
            operations =
                [t!(file_guard::OP_WRITE), t!(file_guard::OP_DELETE)].join(list_separator()),
            allowed =
                ["team:ABCDE12345".into(), t!(file_guard::ALLOW_PLATFORM)].join(list_separator()),
            note = "shared drafts"
        );
        for part in [
            t!(file_guard::DROPPED_NOTICE, count = 2),
            t!(
                file_guard::DROPPED_RULE,
                id = "r2",
                path = shared,
                reason = dropped[0].reason,
                settings = settings
            ),
            // One this build cannot read at all is shown as it was stored.
            t!(
                file_guard::DROPPED_RULE,
                id = "r3",
                path = "/Users/example/Notes",
                reason = "unknown variant",
                settings = serde_json::to_string(&dropped[1].rule).unwrap()
            ),
            r#""operations":["format"]"#.into(),
        ] {
            assert!(view.detail.contains(&part), "{part}: {}", view.detail);
        }
        assert_eq!(view.rules.len(), 1);
        let other = with_status(facts, |status| {
            status.editable = false;
            status.owner = Some(502);
        });
        let view = refreshed(other).view(0);
        assert!(!view.detail.contains("/Users/Shared"), "{}", view.detail);
    }

    /// The editor's hints are gone once a rule is saved, so saving says on
    /// the page what it turned on for blocking reading, and what the rule
    /// stops (Time Machine) or exposes (every Apple program may read).
    #[test]
    fn saving_a_rule_that_stops_time_machine_warns() {
        let mut guard = refreshed(running(ClientState::Running, vec![stored_rule()]));
        let save = |guard: &mut FileGuard, change: &dyn Fn(&mut app::FileGuardRuleView)| {
            guard.intent(&act(Action::Edit), &same);
            let mut typed = guard.view(0).editor.expect("a new rule's editor");
            typed.path = "/Users/example/Secret".into();
            typed.operations = vec!["read".into()];
            typed.refuse_listed = false;
            change(&mut typed);
            guard.intent(
                &app::FileGuardAction {
                    action: Action::SaveRule as i32,
                    rule: Some(typed),
                    ..Default::default()
                },
                &same,
            );
            let view = guard.view(0);
            assert!(view.editor.is_none(), "{}", view.editor_error);
            guard.intent(
                &app::FileGuardAction {
                    action: Action::Remove as i32,
                    rule_id: view.rules.last().unwrap().id.clone(),
                    ..Default::default()
                },
                &same,
            );
            view.message
        };
        let warning = save(&mut guard, &|_| {});
        let saved = |notes: &[Key]| {
            let mut parts = vec![muster_i18n::text(k::file_guard::SAVED)];
            parts.extend(notes.iter().map(|note| muster_i18n::text(*note)));
            sentences(&parts)
        };
        assert_eq!(
            warning,
            saved(&[
                k::file_guard::SAVED_GUARDS_NOTE,
                k::file_guard::SAVED_SNAPSHOT_WARNING
            ])
        );
        assert!(warning.contains("stops Time Machine backups"), "{warning}");
        // Not by allowing Apple's programs or a general-purpose mounter.
        assert!(
            warning.contains("don't turn on “Allow Apple system programs” for this"),
            "{warning}"
        );
        assert!(
            warning.contains("don't exempt a general-purpose mounter such as /sbin/mount_apfs"),
            "{warning}"
        );
        // And what the exception would expose.
        assert!(warning.contains("Full Disk Access"), "{warning}");
        // Only one of Time Machine's programs is not enough.
        let one = save(&mut guard, &|typed| {
            typed.allowed = vec!["signing:platform:com.apple.backupd".into()];
        });
        assert_eq!(one, warning);
        let backupd =
            "signing:platform:com.apple.backupd\nsigning:platform:com.apple.backupd-helper";
        let exempt = save(&mut guard, &|typed| typed.allowed = vec![backupd.into()]);
        assert_eq!(exempt, saved(&[k::file_guard::SAVED_GUARDS_NOTE]));
        // Allowing Apple's programs keeps Time Machine going and lets every
        // process read.
        let platform = save(&mut guard, &|typed| typed.allow_platform_binaries = true);
        assert_eq!(
            platform,
            saved(&[
                k::file_guard::SAVED_GUARDS_NOTE,
                k::file_guard::SAVED_PLATFORM_READ_WARNING
            ])
        );
        let guarded = |typed: &mut app::FileGuardRuleView| {
            typed.operations = ["read", "create", "rename", "link"]
                .map(String::from)
                .to_vec();
        };
        assert_eq!(
            save(&mut guard, &|typed| {
                guarded(typed);
                typed.allow_platform_binaries = true;
            }),
            saved(&[k::file_guard::SAVED_PLATFORM_READ_WARNING])
        );
        for quiet in [
            save(&mut guard, &|typed| {
                guarded(typed);
                typed.allowed = vec![backupd.into()];
            }),
            save(&mut guard, &|typed| typed.audit = true),
            save(&mut guard, &|typed| {
                typed.audit = true;
                typed.allow_platform_binaries = true;
            }),
            save(&mut guard, &|typed| typed.operations = vec!["write".into()]),
        ] {
            assert!(quiet.is_empty(), "{quiet}");
        }
    }

    #[test]
    fn a_pending_cache_clear_is_reported() {
        let facts = with_status(
            running(ClientState::Running, vec![stored_rule()]),
            |status| status.cache_pending = true,
        );
        let view = refreshed(facts).view(0);
        assert!(
            view.detail.contains(&t!(file_guard::CACHE_PENDING)),
            "{}",
            view.detail
        );
        assert!(view.can_edit);
    }

    #[test]
    fn an_extension_left_by_another_build_is_shown_and_editable() {
        let mut facts = running(ClientState::Running, vec![stored_rule()]);
        facts.embedded = false;
        facts.bundle_version.clear();
        facts.properties_known = false;
        facts.installed.clear();
        let mut guard = refreshed(facts);
        let view = guard.view(0);
        assert_eq!(view.state, Phase::Active as i32);
        assert_eq!(view.rules.len(), 1);
        assert!(
            view.detail.contains(&t!(file_guard::ANOTHER_BUILD)),
            "{}",
            view.detail
        );
        assert!(!view.can_install && !view.can_uninstall);
        assert!(view.can_edit);
        // Clearing its rules is the way out from this build.
        guard.intent(
            &app::FileGuardAction {
                action: Action::Remove as i32,
                rule_id: "r1".into(),
                ..Default::default()
            },
            &same,
        );
        let Some(Request::Effect(Step::Apply, bytes)) = guard.intent(&act(Action::Apply), &same)
        else {
            panic!("apply")
        };
        assert!(RuleSet::parse(&bytes).unwrap().rules.is_empty());
    }
}
