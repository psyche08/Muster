//! macOS file protection settings (ADR 0378).
//!
//! Shared Rust owns the whole page: what the extension's install state
//! means, the rule draft and its validation (muster-fileguard), when to ask
//! the OS again, and every label. The shell performs four effects (status,
//! activate, deactivate, apply) and reports facts; it never decides whether
//! a rule is valid or what an install state means.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Allowed, ClientState, DroppedRule, ExtensionStatus, Field, Mode, Operation, READ_GUARDS, Rule,
    RuleError, RuleSet, Scope, SigningTeam,
};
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
                if let Some(status) = &self.status {
                    self.draft = status.rules.rules.clone();
                    self.base_revision = status.rules.revision;
                }
                self.dirty = false;
                self.editor = None;
                self.message.clear();
                None
            }
            Action::OpenSettings => self.settings_url().map(Request::OpenUrl),
        }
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
                    (_, Outcome::Failed) => format!("系统拒绝了请求：{error}"),
                    (Step::Activate, Outcome::NeedsApproval) => {
                        "请在系统设置中允许 Muster 的文件保护扩展。".into()
                    }
                    (_, Outcome::AfterReboot) => "重启这台 Mac 后完成。".into(),
                    (Step::Activate, _) => "扩展已安装。".into(),
                    _ => "扩展已卸载。".into(),
                };
                self.outcome = Some((step, outcome, error));
                self.request(Step::Status, Vec::new())
            }
            Step::Apply => {
                if result.ok && facts.applied {
                    self.dirty = false;
                    self.message = "规则已应用。".into();
                } else {
                    self.message = format!(
                        "扩展没有接受规则：{}",
                        if error.is_empty() {
                            "没有回答"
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
                    if !self.dirty {
                        self.draft = status.rules.rules.clone();
                        self.base_revision = status.rules.revision;
                    }
                    self.loaded = true;
                    self.status = Some(status);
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
            && matches!(
                self.phase().0,
                Phase::AwaitingApproval
                    | Phase::NeedsFullDiskAccess
                    | Phase::Uninstalling
                    | Phase::Error
            )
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

    /// The extension decides who may change its rules; it says so in its
    /// status for the account asking.
    fn can_edit(&self) -> bool {
        self.busy.is_none()
            && self.loaded
            && self.phase().0 == Phase::Active
            && self.status.as_ref().is_some_and(|s| s.editable)
    }

    fn can_apply(&self) -> bool {
        self.can_edit() && self.dirty && self.editor.is_none()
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
            return (Phase::Checking, "正在检查…".into(), String::new());
        };
        // An extension installed by another build keeps enforcing its rules
        // after this one replaced the app; it is shown as it is.
        if !facts.embedded && !facts.reachable {
            return (
                Phase::Unavailable,
                "这个 Muster 版本不含文件保护扩展".into(),
                "文件保护需要带 Endpoint Security 授权签名的构建（MUSTER_FILEGUARD=YES，见 ADR 0378）。".into(),
            );
        }
        if let Some((_, Outcome::AfterReboot, _)) = &self.outcome {
            return (
                Phase::RebootRequired,
                "需要重启".into(),
                "重启这台 Mac 后，扩展的安装或卸载才会完成。".into(),
            );
        }
        let enabled = self.enabled_version().is_some();
        if !enabled && !facts.reachable {
            if facts.installed.iter().any(|i| i.awaiting_approval) {
                return (
                    Phase::AwaitingApproval,
                    "等待你在系统设置中允许".into(),
                    if facts.os_major >= 15 {
                        "打开 系统设置 › 通用 › 登录项与扩展 › 端点安全扩展，允许 Muster。".into()
                    } else {
                        "打开 系统设置 › 隐私与安全性，在“已阻止系统软件”处允许 Muster。".into()
                    },
                );
            }
            if facts.installed.iter().any(|i| i.uninstalling) {
                return (
                    Phase::Uninstalling,
                    "正在卸载".into(),
                    "系统可能要求重启后才能完成卸载。".into(),
                );
            }
            if let Some((Step::Activate, Outcome::Failed, error)) = &self.outcome {
                return (Phase::Error, "安装失败".into(), error.clone());
            }
            let detail = if facts.properties_known || facts.error.is_empty() {
                "安装后，系统会请你在系统设置中允许扩展，并为它打开“完全磁盘访问权限”。".into()
            } else {
                facts.error.clone()
            };
            return (Phase::NotInstalled, "未安装".into(), detail);
        }
        if !facts.reachable {
            return (
                Phase::Error,
                "扩展已启用，但没有回应".into(),
                "它可能仍在启动；如果一直如此，请卸载后重新安装。".into(),
            );
        }
        let Some(status) = &self.status else {
            return (
                Phase::Error,
                "无法读取扩展状态".into(),
                self.status_error.clone(),
            );
        };
        let rules = status.rules.rules.len();
        match status.client {
            ClientState::Running => {
                let mut notes = Vec::new();
                if !status.load_error.is_empty() {
                    notes.push(format!(
                        "已保存的规则无法读取，目前不保护任何文件：{}",
                        status.load_error
                    ));
                }
                // The notices name paths and processes: only for the account
                // that manages the rules (the extension leaves them out for
                // others too).
                if status.editable && !status.dropped_rules.is_empty() {
                    notes.push(dropped_notice(&status.dropped_rules));
                }
                if !facts.embedded {
                    notes.push("这个 Muster 版本不含文件保护扩展；正在运行的扩展由另一个构建安装，仍按这些规则执行。可以在这里修改或清空规则；要卸载扩展，请安装带文件保护的 Muster，或在 系统设置 › 通用 › 登录项与扩展 中关闭它。".into());
                }
                if !status.editable {
                    notes.push(match status.owner {
                        Some(uid) => format!(
                            "这些规则由本机另一个账户（uid {uid}）管理，这里只能查看。"
                        ),
                        None => "只有管理员账户可以设置文件保护规则，这里只能查看。".into(),
                    });
                }
                if status.editable && !status.roots_notice.is_empty() {
                    notes.push(format!("{}。", status.roots_notice));
                }
                if status.cache_pending {
                    notes.push("新规则已生效，但系统暂时拒绝清除旧的判定缓存，扩展正在重试；在此之前，按旧规则缓存的允许结果可能仍然有效。".into());
                }
                if self
                    .enabled_version()
                    .is_some_and(|v| v != facts.bundle_version)
                {
                    notes.push("已启用的扩展与这个 Muster 版本不同，请点“更新扩展”。".into());
                }
                let detail = notes.join("");
                (
                    Phase::Active,
                    if rules == 0 {
                        "已启用，尚无规则".into()
                    } else {
                        format!("已启用，{rules} 条规则")
                    },
                    detail,
                )
            }
            ClientState::NotPermitted => (
                Phase::NeedsFullDiskAccess,
                "需要“完全磁盘访问权限”".into(),
                "在 系统设置 › 隐私与安全性 › 完全磁盘访问权限 中打开 Muster 文件保护（dev.linsheng.muster.fileguard）。".into(),
            ),
            ClientState::NotEntitled => (
                Phase::Error,
                "扩展缺少 Endpoint Security 授权".into(),
                "这个构建的签名不含 com.apple.developer.endpoint-security.client，见 ADR 0378。".into(),
            ),
            ClientState::NotPrivileged => (
                Phase::Error,
                "扩展没有以 root 运行".into(),
                status.client_detail.clone(),
            ),
            ClientState::Starting => (Phase::Error, "扩展正在启动".into(), String::new()),
            ClientState::Failed => (
                Phase::Error,
                "扩展无法连接 Endpoint Security".into(),
                status.client_detail.clone(),
            ),
        }
    }

    pub fn view(&self, now_ms: u64) -> app::FileGuardView {
        let (phase, status, detail) = self.phase();
        let installed_version = self.enabled_version();
        let settings_label = match phase {
            Phase::AwaitingApproval => "打开系统设置",
            Phase::NeedsFullDiskAccess => "打开完全磁盘访问设置",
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
                "更新扩展".into()
            } else {
                "安装扩展".into()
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
        }
    }
}

/// How to write exceptions, and what they trust.
const ALLOWED_HINT: &str = "每行一项：team:团队ID、signing:团队ID:签名标识、signing:platform:签名标识（Apple 系统程序）、path:/可执行文件路径、cdhash:40位十六进制。团队、签名标识和 cdhash 只认启用了强化运行时、要求库验证且不允许调试的程序（Apple 系统程序除外）；关闭了库验证（disable-library-validation）或允许调试（get-task-allow）的程序只能按路径例外。例外信任程序替别的进程做的一切：开着 RunAsNode 的 Electron 应用（如 VS Code，可经 ELECTRON_RUN_AS_NODE、NODE_OPTIONS 或 --inspect 运行任意代码）、脚本解释器和可被脚本驱动的应用，任何进程都能借它们读取或改动受保护的文件。「允许 Apple 系统程序」同样放行 cat、cp、mv、rm、sh、zsh、osascript 等命令行工具：任何进程运行它们就能读取或改动受保护的文件，只在任何 Apple 程序都可以做这条规则阻止的操作时打开。";

/// What a block rule that protects reading also blocks, and why
/// (`muster_fileguard::READ_GUARDS`). A nullfs mount is read-only, so
/// nothing is moved into the mount itself: the guards keep a protected file
/// from being moved or linked into a folder that a mount shows elsewhere,
/// and such a folder from being moved into the protected tree.
const READ_GUARDS_HINT: &str = "阻止读取的规则同时阻止三项操作：新建、重命名或移动、硬链接（保存时自动打开）。否则可以把这里的文件移进或链接到一个正被装载到别处显示的文件夹（例如已被隔离启动的应用的原文件夹），或把这样的文件夹移进这里，再从装载点读取。";

/// Why a block rule that protects reading files on the startup disk needs
/// the backup programs exempt (it refuses mounting the disk's snapshots),
/// what not to do instead, and what exempting a mounter exposes: what it
/// mounts is not followed.
const SNAPSHOT_HINT: &str = "这条规则阻止读取启动磁盘上的文件，也就阻止装载启动磁盘的快照。要让 Time Machine 继续备份，请在例外里加入 signing:platform:com.apple.backupd 和 signing:platform:com.apple.backupd-helper；不要为此打开「允许 Apple 系统程序」，那样任何进程运行 cat、cp 等命令行工具就能读取这里的文件。其他装载快照来备份的程序，需要为它自己装载快照的辅助程序加例外；不要例外 /sbin/mount_apfs 这样的通用装载工具，否则任何 root 进程都能随时把快照装载到任意位置，再从那里读取这里的文件。注意：例外的程序装载的快照或 nullfs 宗卷，在卸载之前会把这里的文件显示在没有规则监视的路径下。Time Machine 不只在备份时装载本地快照，浏览备份时也会装载；它把快照装载在需要“完全磁盘访问权限”才能进入的位置，装载期间有这项权限的进程可以经快照读取这里的文件。例外 Launch Services（signing:platform:com.apple.lsd）暴露得更多：应用包里含有这里文件的应用被隔离启动（App Translocation）时，装载点在启动这个应用的用户自己的临时目录下，装载期间这个用户的任何进程以及 root 不需要完全磁盘访问权限就能经它读取这些文件；任何进程都能打开这里已被隔离的应用，或给应用加上 com.apple.quarantine 属性再打开它，来触发隔离启动。阻止修改扩展属性只能阻止给这里面的应用加隔离属性；应用包含这里的文件时，给应用包本身加属性不受规则约束。";

/// What the page says when a saved rule stops Time Machine.
const SAVED_SNAPSHOT_WARNING: &str = "这条规则会让 Time Machine 停止备份：它阻止读取启动磁盘上的文件，也就阻止装载启动磁盘的快照，而例外里没有 signing:platform:com.apple.backupd 和 signing:platform:com.apple.backupd-helper。要继续备份，请加上这两项例外，不要为此打开「允许 Apple 系统程序」；其他装载快照来备份的程序，需要为它自己装载快照的辅助程序加例外，不要例外 /sbin/mount_apfs 这样的通用装载工具。加上例外后，Time Machine 装载本地快照期间（备份或浏览备份时），有“完全磁盘访问权限”的进程可以经快照读取这里的文件。";

/// What the page says when a saved block rule that protects reading allows
/// Apple's programs.
const SAVED_PLATFORM_READ_WARNING: &str = "这条规则阻止读取，却打开了「允许 Apple 系统程序」：任何进程运行 cat、cp 等 Apple 命令行工具就能读取这里的文件，读取保护基本不起作用。如果是为了让 Time Machine 继续备份，请关闭它，改为在例外里加入 signing:platform:com.apple.backupd 和 signing:platform:com.apple.backupd-helper。";

/// What the page says when saving turned on what blocking reading needs
/// (`muster_fileguard::READ_GUARDS`).
const SAVED_GUARDS_NOTE: &str =
    "阻止读取的规则必须同时阻止新建、重命名或移动、硬链接三项操作，已为这条规则一并打开。";

/// What the page says once `rule` is saved from what the owner typed:
/// what saving turned on, and what the rule stops or exposes.
fn saved_message(typed: &app::FileGuardRuleView, rule: &Rule) -> String {
    let blocks_reading = rule.mode == Mode::Block && rule.operations.contains(&Operation::Read);
    let mut parts = Vec::new();
    if blocks_reading
        && READ_GUARDS
            .iter()
            .any(|guard| !typed.operations.iter().any(|key| key == guard.key()))
    {
        parts.push(SAVED_GUARDS_NOTE);
    }
    if stops_time_machine(rule) {
        parts.push(SAVED_SNAPSHOT_WARNING);
    }
    if blocks_reading && rule.allow_platform_binaries {
        parts.push(SAVED_PLATFORM_READ_WARNING);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("已保存。{}", parts.concat())
    }
}

/// The stored rules the extension left out, with what each was, so that
/// the owner can make it again.
fn dropped_notice(dropped: &[DroppedRule]) -> String {
    let mut notice = format!(
        "保存的规则中有 {} 条这个版本不再接受，已移除，下次应用后不再保存；如需保留，请按原设置修改后重新添加。",
        dropped.len()
    );
    for rule in dropped {
        let (id, path) = (rule.text("id"), rule.text("path"));
        let settings = match serde_json::from_value::<Rule>(rule.rule.clone()) {
            Ok(stored) => {
                let scope = match stored.scope {
                    Scope::Subtree => "整个目录",
                    Scope::Exact => "仅此路径",
                };
                let mode = match stored.mode {
                    Mode::Block => "阻止",
                    Mode::Audit => "仅记录",
                };
                let operations = stored
                    .operations
                    .iter()
                    .map(|op| label(*op))
                    .collect::<Vec<_>>()
                    .join("、");
                let mut allowed: Vec<String> =
                    stored.allowed.iter().map(ToString::to_string).collect();
                if stored.allow_platform_binaries {
                    allowed.push("允许 Apple 系统程序".into());
                }
                let allowed = if allowed.is_empty() {
                    "无".into()
                } else {
                    allowed.join("、")
                };
                let note = if stored.note.is_empty() {
                    "无"
                } else {
                    stored.note.as_str()
                };
                format!("{scope} · {mode} · 操作：{operations} · 例外：{allowed} · 备注：{note}")
            }
            // A rule this build cannot read at all: as it was stored.
            Err(_) => serde_json::to_string(&rule.rule).unwrap_or_default(),
        };
        notice.push_str(&format!(
            "规则 {id}（{path}）：{}。原设置：{settings}。",
            rule.reason
        ));
    }
    notice
}

/// Whether `rule` refuses Time Machine the snapshots of the startup disk: a
/// block rule there that protects reading, with neither both of Time
/// Machine's programs exempt nor Apple's programs allowed.
fn stops_time_machine(rule: &Rule) -> bool {
    let exempt = |program: &str| {
        rule.allowed.iter().any(|allowed| {
            matches!(allowed, Allowed::Signing { team: SigningTeam::Platform, id } if id == program)
        })
    };
    rule.mode == Mode::Block
        && rule.operations.contains(&Operation::Read)
        && !muster_fileguard::within(&rule.path, "/Volumes")
        && !rule.allow_platform_binaries
        && !(exempt("com.apple.backupd") && exempt("com.apple.backupd-helper"))
}

/// The exceptions hint for the rule in the editor, if any.
fn allowed_hint(rule: Option<&app::FileGuardRuleView>) -> String {
    let blocks_reading = rule
        .filter(|rule| !rule.audit && rule.operations.iter().any(|op| op == Operation::Read.key()));
    match blocks_reading {
        None => ALLOWED_HINT.into(),
        Some(rule) if muster_fileguard::within(&rule.path, "/Volumes") => {
            format!("{ALLOWED_HINT}{READ_GUARDS_HINT}")
        }
        Some(_) => format!("{ALLOWED_HINT}{READ_GUARDS_HINT}{SNAPSHOT_HINT}"),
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
        Operation::Read => "读取",
        Operation::Write => "写入",
        Operation::Truncate => "截断",
        Operation::Create => "新建",
        Operation::Delete => "删除",
        Operation::Rename => "重命名或移动",
        Operation::Link => "硬链接",
        Operation::Clone => "克隆或复制",
        Operation::Exchange => "交换内容",
        Operation::Extattr => "扩展属性",
        Operation::Acl => "访问控制列表",
        Operation::Mode => "权限",
        Operation::Owner => "所有者",
        Operation::Flags => "文件标志",
        Operation::Mount => "挂载宗卷",
        Operation::Chroot => "更改根目录",
    }
}

fn rule_view(rule: &Rule) -> app::FileGuardRuleView {
    let scope = match rule.scope {
        Scope::Subtree => "整个目录",
        Scope::Exact => "仅此路径",
    };
    let mode = match rule.mode {
        Mode::Block => "阻止",
        Mode::Audit => "仅记录",
    };
    let operations = if rule.operations.len() == Operation::ALL.len() - 1
        && !rule.operations.contains(&Operation::Read)
    {
        "所有修改".to_string()
    } else {
        rule.operations
            .iter()
            .map(|op| label(*op))
            .collect::<Vec<_>>()
            .join("、")
    };
    let exceptions = rule.allowed.len() + usize::from(rule.allow_platform_binaries);
    let mut summary = format!("{scope} · {mode} · {operations}");
    if exceptions > 0 {
        summary.push_str(&format!(" · {exceptions} 项例外"));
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
    }
}

fn new_rule_view() -> app::FileGuardRuleView {
    app::FileGuardRuleView {
        subtree: true,
        operations: Operation::ALL
            .into_iter()
            .filter(|op| op.default_on())
            .map(|op| op.key().into())
            .collect(),
        ..Default::default()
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
            message: format!("未知操作 {key}"),
        })?);
    }
    let mut allowed = Vec::new();
    for line in typed.allowed.iter().flat_map(|l| l.lines()) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let entry: Allowed = match line.split_once(':') {
            Some((kind, path)) if kind.eq_ignore_ascii_case("path") => {
                format!("path:{}", resolve(path).path).parse()?
            }
            _ => line.parse()?,
        };
        allowed.push(entry);
    }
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
        allow_platform_binaries: typed.allow_platform_binaries,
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
        return refuse(format!(
            "{} 是一个指向不存在位置（或无法跟随）的符号链接：内核报告的是它指向的路径，请直接填写那个路径",
            rule.path
        ));
    }
    if !resolved.parent_exists {
        return refuse(format!(
            "{} 所在的文件夹还不存在：请先创建它，只有最后一级可以尚不存在",
            rule.path
        ));
    }
    if rule.mode == Mode::Block && !resolved.startup_volume {
        return refuse(format!(
            "{} 不在启动磁盘上：把宗卷卸载后装载到别处就能绕过阻止规则；请改为仅记录",
            rule.path
        ));
    }
    if rule.mode == Mode::Block
        && rule.scope == Scope::Subtree
        && let Some(mount) = resolved.volumes_inside.first()
    {
        return refuse(format!(
            "{mount} 挂载着另一个宗卷：把它卸载后装载到别处就能绕过 {} 的阻止规则；请先推出它，或改为仅记录",
            rule.path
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
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", seconds / 60),
        3600..86_400 => format!("{} 小时前", seconds / 3600),
        _ => format!("{} 天前", seconds / 86_400),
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
            note: String::new(),
        }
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
        assert_eq!(view.install_label, "安装扩展");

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
        assert_eq!(view.settings_label, "打开系统设置");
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
        assert_eq!(view.status, "已启用，1 条规则");
        assert!(view.can_edit && !view.can_install && view.can_uninstall);
        assert!(!guard.wants_poll());
        assert_eq!(view.rules.len(), 1);
        assert_eq!(view.rules[0].allowed, ["team:ABCDE12345"]);
        assert_eq!(
            view.rules[0].summary,
            "整个目录 · 阻止 · 写入、删除 · 1 项例外"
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
        assert_eq!(view.install_label, "更新扩展");
        assert!(view.detail.contains("更新扩展"));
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
    }

    #[test]
    fn the_exceptions_hint_warns_when_a_rule_stops_snapshot_backups() {
        let warns = |hint: &str| {
            hint.contains(
                "signing:platform:com.apple.backupd 和 signing:platform:com.apple.backupd-helper",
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
        assert!(hint.starts_with("每行一项"), "{hint}");
        assert!(warns(&hint), "{hint}");
        // Not by allowing every Apple program, which reads for anyone.
        assert!(
            hint.contains("不要为此打开「允许 Apple 系统程序」"),
            "{hint}"
        );
        // Other backup programs need their own helper that mounts the
        // snapshot, not a general-purpose mounter.
        assert!(hint.contains("它自己装载快照的辅助程序"), "{hint}");
        assert!(hint.contains("不要例外 /sbin/mount_apfs"), "{hint}");
        assert!(!hint.contains("path:/sbin/mount_apfs"), "{hint}");
        // What exempting a program that mounts snapshots, or translocates
        // apps, exposes: what it mounts is not followed.
        assert!(hint.contains("没有规则监视的路径"), "{hint}");
        assert!(hint.contains("完全磁盘访问权限"), "{hint}");
        assert!(hint.contains("浏览备份"), "{hint}");
        assert!(hint.contains("com.apple.lsd"), "{hint}");
        assert!(hint.contains("自己的临时目录"), "{hint}");
        assert!(hint.contains("com.apple.quarantine"), "{hint}");
        // Allowing Apple's programs lets anyone read, not only write.
        assert!(hint.contains("读取或改动受保护的文件"), "{hint}");
        // And what blocking reading guards too.
        assert!(hint.contains(READ_GUARDS_HINT), "{hint}");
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
            format!("{ALLOWED_HINT}{READ_GUARDS_HINT}")
        );
        for plain in [
            rule("/Users/example/Secret", true, "read"),
            rule("/Users/example/Secret", false, "write"),
        ] {
            assert_eq!(allowed_hint(Some(&plain)), ALLOWED_HINT);
        }
    }

    #[test]
    fn rules_are_edited_validated_by_rust_and_applied_as_one_set() {
        let mut guard = refreshed(running(ClientState::Running, vec![stored_rule()]));
        assert_eq!(guard.intent(&act(Action::Edit), &same), None);
        let editor = guard.view(0).editor.expect("a new rule's editor");
        assert!(editor.subtree);
        assert!(!editor.operations.contains(&"read".to_string()));
        assert_eq!(editor.operations.len(), Operation::ALL.len() - 1);

        // Invalid: the root, and an allowed process Rust cannot parse.
        let mut typed = app::FileGuardRuleView {
            path: "/".into(),
            operations: vec!["write".into()],
            allowed: vec!["com.example.tool".into()],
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
        assert_eq!(guard.view(0).message, "规则已应用。");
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
        assert_eq!(view.events[0].time, "1 分钟前");
        assert_eq!(view.events[0].process, "/bin/rm (com.apple.rm)");
        assert_eq!(view.events[0].operation, "删除");
        assert_eq!(view.events[1].time, "3 分钟前");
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
        assert!(
            view.editor_error.contains("符号链接"),
            "{}",
            view.editor_error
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
        assert_eq!(label(Operation::Mount), "挂载宗卷");
        assert_eq!(label(Operation::Chroot), "更改根目录");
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
        assert!(
            view.editor_error.contains("还不存在"),
            "{}",
            view.editor_error
        );

        let removable = |p: &str| Resolved {
            startup_volume: false,
            ..same(p)
        };
        guard.intent(&save(&typed), &removable);
        assert!(guard.view(0).editor_error.contains("启动磁盘"));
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
        assert!(view.detail.contains("uid 502"), "{}", view.detail);
        assert_eq!(guard.intent(&act(Action::Edit), &same), None);
        assert!(guard.view(0).editor.is_none());

        let nobody = with_status(running(ClientState::Running, Vec::new()), |status| {
            status.editable = false;
        });
        let view = refreshed(nobody).view(0);
        assert!(view.detail.contains("管理员"), "{}", view.detail);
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
        for part in [
            "有 2 条这个版本不再接受，已移除，下次应用后不再保存".to_string(),
            format!("规则 r2（{shared}）：{shared} 直接位于 /Users 下。"),
            "整个目录 · 阻止 · 操作：写入、删除 · 例外：team:ABCDE12345、允许 Apple 系统程序 · 备注：shared drafts。".into(),
            // One this build cannot read at all is shown as it was stored.
            r#"规则 r3（/Users/example/Notes）：unknown variant。原设置：{"#.into(),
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
        assert_eq!(
            warning,
            format!("已保存。{SAVED_GUARDS_NOTE}{SAVED_SNAPSHOT_WARNING}")
        );
        assert!(warning.contains("Time Machine 停止备份"), "{warning}");
        // Not by allowing Apple's programs or a general-purpose mounter.
        assert!(warning.contains("不要为此打开"), "{warning}");
        assert!(warning.contains("不要例外 /sbin/mount_apfs"), "{warning}");
        // And what the exception would expose.
        assert!(warning.contains("完全磁盘访问权限"), "{warning}");
        // Only one of Time Machine's programs is not enough.
        let one = save(&mut guard, &|typed| {
            typed.allowed = vec!["signing:platform:com.apple.backupd".into()];
        });
        assert_eq!(one, warning);
        let backupd =
            "signing:platform:com.apple.backupd\nsigning:platform:com.apple.backupd-helper";
        let exempt = save(&mut guard, &|typed| typed.allowed = vec![backupd.into()]);
        assert_eq!(exempt, format!("已保存。{SAVED_GUARDS_NOTE}"));
        // Allowing Apple's programs keeps Time Machine going and lets every
        // process read.
        let platform = save(&mut guard, &|typed| typed.allow_platform_binaries = true);
        assert_eq!(
            platform,
            format!("已保存。{SAVED_GUARDS_NOTE}{SAVED_PLATFORM_READ_WARNING}")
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
            format!("已保存。{SAVED_PLATFORM_READ_WARNING}")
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
        assert!(view.detail.contains("缓存"), "{}", view.detail);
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
        assert!(view.detail.contains("另一个构建"), "{}", view.detail);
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
