//! The rule model, its validation and its stored format.
//!
//! A [`RuleSet`] is what the settings page edits, what the app sends to the
//! extension and what the extension keeps on disk. Both sides parse it with
//! [`RuleSet::parse`], so a set the extension stores has passed the same
//! checks twice. Messages are written for the settings page.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::engine::watch_prefixes;
use crate::names::within;

/// The stored format's name and the version this code writes. It also
/// reads [`FORMAT_V1`], ADR 0023's rules, and converts them on reading.
pub const FORMAT: &str = "muster.fileguard.rules";
pub const FORMAT_VERSION: u32 = 2;
pub const FORMAT_V1: u32 = 1;
pub const MAX_RULES: usize = 128;
/// Processes per list (block list or allow list) of a rule.
pub const MAX_ALLOWED: usize = 32;
/// Characters in a policy name.
pub const MAX_POLICY_NAME: usize = 64;
/// Darwin's PATH_MAX. A longer path is reported truncated by the kernel.
pub const MAX_PATH: usize = 1024;
pub const MAX_NOTE: usize = 200;
/// Characters in the note of one list entry.
pub const MAX_ENTRY_NOTE: usize = 100;
const MAX_ID: usize = 64;
const MAX_SIGNING_ID: usize = 255;

/// macOS's own trees. A rule there would fight system updates and SIP;
/// `/usr/local` is the administrator's.
const SYSTEM_ROOTS: &[&str] = &[
    "/System",
    "/bin",
    "/sbin",
    "/usr",
    "/dev",
    "/cores",
    "/Library/Apple",
    "/private/var/db",
    "/private/var/vm",
    "/private/var/run",
];
const SYSTEM_EXCEPTIONS: &[&str] = &["/usr/local"];
/// Every account's temporary files and caches (`DARWIN_USER_TEMP_DIR`,
/// `DARWIN_USER_CACHE_DIR`). No rule may name anything in it.
const TEMPORARY_TREE: &str = "/private/var/folders";
/// Directories the system writes all the time. A rule may name something
/// inside them, not the whole tree.
const BUSY_TREES: &[&str] = &[
    "/private/var",
    // Every user's and daemon's temporary files and caches.
    "/private/var/folders",
    "/private/tmp",
    "/private/etc",
    "/Library/Caches",
    "/Library/Logs",
    "/Library/Preferences",
    "/Library/Application Support",
    // root's home.
    "/private/var/root/Library",
    "/private/var/root/Library/Caches",
];

/// What a rule can forbid. Every Endpoint Security event maps to one or
/// more of these (`engine::operations_for`); a rule objects to an event when
/// it covers any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Opening for reading; also the source of a clone or copy.
    Read,
    /// Opening for writing; also truncation and exchanging contents.
    Write,
    Truncate,
    /// A new name inside a protected tree (or the protected path itself).
    Create,
    /// Unlinking.
    Delete,
    /// Renaming or moving within the rule, and to the path. Moving a
    /// covered file out of the rule, renaming anything onto a covered file
    /// (which replaces it, or swaps it out, and is how the kernel reports a
    /// rename that only changes a covered name's spelling), and moving or
    /// removing a directory above the path are refused by any rule, as
    /// every operation it protects.
    Rename,
    /// A hard link inside the rule, or to the path. A hard link that gives
    /// a covered file a name outside the rule is refused by any rule, as
    /// every operation it protects.
    Link,
    /// `clonefile` and `copyfile`, from or to the path, or of a directory
    /// above it.
    Clone,
    /// `exchangedata`, which moves a covered file's content to the other
    /// file: refused by any rule, as every operation it protects.
    Exchange,
    /// Setting or removing extended attributes.
    Extattr,
    Acl,
    Mode,
    Owner,
    /// `chflags`, such as clearing an immutable flag.
    Flags,
    /// Not part of any rule ([`Operation::ALL`] leaves it out): what a
    /// record names when a volume was to be mounted over a protected path,
    /// inside it or above it, which every rule refuses, or a writable mount
    /// that shows protected files elsewhere.
    Mount,
    /// Not part of any rule either: what a record names when a process was
    /// to make a protected path, a directory inside it or one above it its
    /// root directory (`chroot`), which every rule refuses. Paths the
    /// kernel names for such a process start at its new root, so they
    /// would no longer match the rules.
    Chroot,
}

impl Operation {
    pub const ALL: [Operation; 14] = [
        Operation::Read,
        Operation::Write,
        Operation::Truncate,
        Operation::Create,
        Operation::Delete,
        Operation::Rename,
        Operation::Link,
        Operation::Clone,
        Operation::Exchange,
        Operation::Extattr,
        Operation::Acl,
        Operation::Mode,
        Operation::Owner,
        Operation::Flags,
    ];

    pub const fn bit(self) -> u16 {
        1 << self as u16
    }

    pub fn key(self) -> &'static str {
        match self {
            Operation::Read => "read",
            Operation::Write => "write",
            Operation::Truncate => "truncate",
            Operation::Create => "create",
            Operation::Delete => "delete",
            Operation::Rename => "rename",
            Operation::Link => "link",
            Operation::Clone => "clone",
            Operation::Exchange => "exchange",
            Operation::Extattr => "extattr",
            Operation::Acl => "acl",
            Operation::Mode => "mode",
            Operation::Owner => "owner",
            Operation::Flags => "flags",
            Operation::Mount => "mount",
            Operation::Chroot => "chroot",
        }
    }

    pub fn from_key(key: &str) -> Option<Operation> {
        Operation::ALL.into_iter().find(|op| op.key() == key)
    }

    /// A new rule protects every operation, reading included (ADR 0023).
    pub fn default_on(self) -> bool {
        Operation::ALL.contains(&self)
    }

    /// The operations in `bits`, in catalog order.
    pub fn from_bits(bits: u16) -> impl Iterator<Item = Operation> {
        Operation::ALL
            .into_iter()
            .filter(move |op| bits & op.bit() != 0)
    }
}

/// Block denies the event; audit lets it happen and records it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Block,
    Audit,
}

/// A rule covers its path alone, or the path and everything below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Subtree,
    Exact,
}

/// Who signed an allowed signing identifier. A bare signing identifier is
/// not an identity (anyone can sign anything with any identifier), so it is
/// always qualified by a team or by Apple's platform signature.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SigningTeam {
    Platform,
    Team(String),
}

/// A process a rule lets through. Written as `team:ABCDE12345`,
/// `signing:ABCDE12345:com.example.tool`, `signing:platform:com.apple.cp`,
/// `path:/usr/local/bin/tool` or `cdhash:<40 hex digits>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Allowed {
    Team(String),
    Signing {
        team: SigningTeam,
        id: String,
    },
    /// The executable's real path. It identifies a location, not code:
    /// only as strong as whoever may write there.
    Path(String),
    CdHash([u8; 20]),
}

/// One entry of a rule's block list or allow list (ADR 0023): a process
/// identity, and whether it counts only for the process that touches the
/// file (the accessor) or for the accessor and any of its ancestors.
/// Written as [`Allowed`] writes it for the accessor, and with `tree:`
/// before it for the whole process tree: `tree:team:ABCDE12345`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Listed {
    pub who: Allowed,
    pub tree: bool,
}

/// What a rule does to a process that neither of its lists decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Others {
    /// Stopped: the allow list names who may (an allow list).
    #[default]
    Block,
    /// Let through: the block list names who may not (a block list).
    Allow,
}

/// The part of a rule a problem is about, so the editor can say where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Set,
    Id,
    Path,
    Operations,
    Allowed,
    Refused,
    Name,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct RuleError {
    pub field: Field,
    pub message: String,
}

impl RuleError {
    fn new(field: Field, message: impl Into<String>) -> RuleError {
        RuleError {
            field,
            message: message.into(),
        }
    }
}

/// One protected path of a policy (ADR 0023). Rules with the same
/// `policy` name and the same settings are one policy, which the settings
/// page edits as a whole, the way MSanta's Policy Center edits a policy
/// with several protected paths.
///
/// Who may touch the path is decided as MSanta decides it: from the
/// process that touches the file towards launchd, the closest process
/// that an entry of either list names decides, and the block list wins
/// over the allow list at the same depth. The accessor is matched by every
/// entry, an ancestor only by `tree:` entries. A process that no entry
/// decides gets `others`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    /// The policy's name; empty: a policy of its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy: String,
    pub path: String,
    #[serde(default)]
    pub scope: Scope,
    pub operations: Vec<Operation>,
    #[serde(default)]
    pub mode: Mode,
    /// Kept but not enforced; the extension does not watch it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(default)]
    pub others: Others,
    /// The block list: named by what a process claims (team ID first, ADR
    /// 0023), as a process gains nothing by claiming to be one it stops.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<Listed>,
    /// The allow list: named by an identity the process's signature
    /// proves, or by its executable's path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<Listed>,
    /// Any valid Apple platform binary (Finder, `cp`, `rm`, Spotlight, …)
    /// that touches the file itself: an allow-list entry for the accessor.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_platform_binaries: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// What each list entry is, in the owner's words ("ChatGPT"), keyed by
    /// the entry as [`Allowed`] writes it (`team:ABCDE12345`), whichever
    /// list holds it and whatever its scope. Shown, never enforced.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, String>,
}

/// A rule as ADR 0023 stored it (format version 1): either an allow list
/// that stops everyone else, or with `refused` a block list that stops
/// only the processes it names.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleV1 {
    id: String,
    path: String,
    #[serde(default)]
    scope: Scope,
    operations: Vec<Operation>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    allowed: Vec<Allowed>,
    #[serde(default)]
    allow_platform_binaries: bool,
    #[serde(default)]
    refused: Option<Vec<Allowed>>,
    #[serde(default)]
    note: String,
}

impl From<RuleV1> for Rule {
    fn from(old: RuleV1) -> Rule {
        let actor = |list: Vec<Allowed>| list.into_iter().map(Listed::from).collect();
        let (others, refused, allowed, allow_platform_binaries) = match old.refused {
            Some(refused) => (Others::Allow, actor(refused), Vec::new(), false),
            None => (
                Others::Block,
                Vec::new(),
                actor(old.allowed),
                old.allow_platform_binaries,
            ),
        };
        Rule {
            id: old.id,
            policy: String::new(),
            path: old.path,
            scope: old.scope,
            operations: old.operations,
            mode: old.mode,
            disabled: false,
            others,
            refused,
            allowed,
            allow_platform_binaries,
            note: old.note,
            notes: BTreeMap::new(),
        }
    }
}

/// One stored rule, read as the set's version wrote it.
fn rule_from(value: serde_json::Value, version: u32) -> Result<Rule, RuleError> {
    let rule = if version == FORMAT_V1 {
        serde_json::from_value::<RuleV1>(value).map(Rule::from)
    } else {
        serde_json::from_value::<Rule>(value)
    };
    rule.map_err(|e| RuleError::new(Field::Set, format!("无法读取规则：{e}")))
}

/// The default policy's paths (ADR 0023): the coding agents' own folders,
/// which hold their sign-ins, settings and transcripts. Written from the
/// home folder; the settings page resolves them as it resolves a typed
/// path.
pub const DEFAULT_PATHS: [&str; 2] = ["~/.claude", "~/.codex"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredSet")]
pub struct RuleSet {
    pub format: String,
    pub version: u32,
    /// Raised by the app on every apply; shown, never trusted for ordering.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

/// A set as stored, its rules not read yet: they are read as its version
/// wrote them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSet {
    format: String,
    version: u32,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    rules: Vec<serde_json::Value>,
}

impl StoredSet {
    /// The set without its rules, in this version, and the version its
    /// rules are written in.
    fn head(&self) -> (RuleSet, u32) {
        let version = if self.version == FORMAT_V1 {
            FORMAT_VERSION
        } else {
            self.version
        };
        let head = RuleSet {
            format: self.format.clone(),
            version,
            revision: self.revision,
            rules: Vec::new(),
        };
        (head, self.version)
    }
}

impl TryFrom<StoredSet> for RuleSet {
    type Error = RuleError;

    fn try_from(stored: StoredSet) -> Result<RuleSet, RuleError> {
        let (head, version) = stored.head();
        let head = head.check_head()?;
        let rules = stored
            .rules
            .into_iter()
            .map(|value| rule_from(value, version))
            .collect::<Result<_, _>>()?;
        Ok(RuleSet { rules, ..head })
    }
}

impl Default for RuleSet {
    fn default() -> RuleSet {
        RuleSet::new(0, Vec::new())
    }
}

impl RuleSet {
    pub fn new(revision: u64, rules: Vec<Rule>) -> RuleSet {
        RuleSet {
            format: FORMAT.into(),
            version: FORMAT_VERSION,
            revision,
            rules,
        }
    }

    /// Reads a stored or received set and checks it completely.
    pub fn parse(bytes: &[u8]) -> Result<RuleSet, RuleError> {
        let set: RuleSet = serde_json::from_slice(bytes)
            .map_err(|e| RuleError::new(Field::Set, format!("无法读取规则：{e}")))?;
        set.normalize()
    }

    /// Reads the set the extension stored, which an earlier build may have
    /// checked less strictly: a rule this build refuses is left out and
    /// returned as it was stored, with why ([`DroppedRule`]), and the others
    /// stay in force. Only a set that cannot be read at all, or is of
    /// another format or version, is an error.
    pub fn parse_stored(bytes: &[u8]) -> Result<(RuleSet, Vec<DroppedRule>), RuleError> {
        let stored: StoredSet = serde_json::from_slice(bytes)
            .map_err(|e| RuleError::new(Field::Set, format!("无法读取规则：{e}")))?;
        let (head, version) = stored.head();
        let empty = head.normalize()?;
        let mut rules: Vec<Rule> = Vec::new();
        let mut dropped = Vec::new();
        for value in stored.rules {
            let checked = rule_from(value.clone(), version)
                .and_then(Rule::normalize)
                .and_then(|rule| admit(&rules, rule));
            match checked {
                Ok(rule) => rules.push(rule),
                Err(e) => dropped.push(DroppedRule {
                    rule: value,
                    reason: e.message,
                }),
            }
        }
        Ok((RuleSet { rules, ..empty }, dropped))
    }

    /// The canonical stored form.
    pub fn to_json(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// Checks the whole set and returns it in canonical form.
    pub fn normalize(self) -> Result<RuleSet, RuleError> {
        let set = self.check_head()?;
        if set.rules.len() > MAX_RULES {
            return Err(RuleError::new(
                Field::Set,
                format!("最多 {MAX_RULES} 条规则"),
            ));
        }
        let mut rules: Vec<Rule> = Vec::with_capacity(set.rules.len());
        for rule in set.rules {
            let rule = admit(&rules, rule.normalize()?)?;
            rules.push(rule);
        }
        Ok(RuleSet {
            rules,
            ..RuleSet::new(set.revision, Vec::new())
        })
    }

    /// The format and version, which must be this code's.
    fn check_head(self) -> Result<RuleSet, RuleError> {
        if self.format != FORMAT {
            return Err(RuleError::new(
                Field::Set,
                format!("规则格式 {:?} 不是 {FORMAT}", self.format),
            ));
        }
        if self.version != FORMAT_VERSION {
            return Err(RuleError::new(
                Field::Set,
                format!(
                    "规则版本 {} 不受支持（这个 Muster 读取版本 {FORMAT_V1} 和 {FORMAT_VERSION}）",
                    self.version
                ),
            ));
        }
        Ok(self)
    }

    /// The first `rN` identifier no rule uses.
    pub fn next_id(rules: &[Rule]) -> String {
        (1..)
            .map(|n| format!("r{n}"))
            .find(|id| rules.iter().all(|r| &r.id != id))
            .unwrap_or_default()
    }
}

/// A stored rule this build refuses ([`RuleSet::parse_stored`]): the rule
/// as it was stored, so that its owner can make it again, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedRule {
    pub rule: serde_json::Value,
    pub reason: String,
}

impl DroppedRule {
    /// A text field of the stored rule (`id`, `path`, `note`, ...), empty
    /// when it has none.
    pub fn text(&self, key: &str) -> &str {
        self.rule
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
    }
}

/// `rule` (already checked on its own) next to `rules`: a set holds at most
/// [`MAX_RULES`], each id once, and one rule per path and scope.
fn admit(rules: &[Rule], rule: Rule) -> Result<Rule, RuleError> {
    if rules.len() >= MAX_RULES {
        return Err(RuleError::new(
            Field::Set,
            format!("最多 {MAX_RULES} 条规则"),
        ));
    }
    if rules.iter().any(|r| r.id == rule.id) {
        return Err(RuleError::new(
            Field::Id,
            format!("规则编号 {} 重复", rule.id),
        ));
    }
    if let Some(other) = rules.iter().find(|r| {
        r.scope == rule.scope && within(&r.path, &rule.path) && within(&rule.path, &r.path)
    }) {
        return Err(RuleError::new(
            Field::Path,
            format!("{} 已有一条同样范围的规则（{}）", rule.path, other.id),
        ));
    }
    Ok(rule)
}

/// What a block rule that protects reading also protects. A mount that
/// shows a directory elsewhere (an app Launch Services translocates, a
/// nullfs mount) keeps showing it after it is moved, so moving a directory
/// into the rule, or giving a protected file a second name in one, would
/// let its files be read through such a mount where no rule watches.
pub const READ_GUARDS: [Operation; 3] = [Operation::Create, Operation::Rename, Operation::Link];

impl Rule {
    /// Checks this rule on its own and returns it in canonical form: sorted,
    /// deduplicated operations and allowed processes. A block rule that
    /// protects reading also protects [`READ_GUARDS`].
    pub fn normalize(mut self) -> Result<Rule, RuleError> {
        validate_id(&self.id)?;
        validate_protected_path(&self.path, self.mode)?;
        if self.mode == Mode::Block && self.operations.contains(&Operation::Read) {
            self.operations.extend(READ_GUARDS);
        }
        self.operations.sort();
        self.operations.dedup();
        if self.operations.contains(&Operation::Mount) {
            return Err(RuleError::new(
                Field::Operations,
                "挂载不是可选的操作：每条规则都会拒绝把宗卷挂载到它保护的位置",
            ));
        }
        if self.operations.contains(&Operation::Chroot) {
            return Err(RuleError::new(
                Field::Operations,
                "更改根目录不是可选的操作：每条规则都会拒绝把它保护的位置设为根目录",
            ));
        }
        if self.operations.is_empty() {
            return Err(RuleError::new(
                Field::Operations,
                "至少选择一种要保护的操作",
            ));
        }
        for (list, field, what) in [
            (&mut self.allowed, Field::Allowed, "允许名单"),
            (&mut self.refused, Field::Refused, "阻止名单"),
        ] {
            if list.len() > MAX_ALLOWED {
                return Err(RuleError::new(
                    field,
                    format!("{what}最多 {MAX_ALLOWED} 项"),
                ));
            }
            for listed in list.iter() {
                listed
                    .who
                    .validate()
                    .map_err(|e| RuleError { field, ..e })?;
            }
            list.sort();
            list.dedup();
        }
        if let Some(both) = self.refused.iter().find(|l| self.allowed.contains(l)) {
            return Err(RuleError::new(
                Field::Allowed,
                format!("{both} 同时在阻止名单和允许名单里；阻止名单优先，请从其中一个名单删去它"),
            ));
        }
        self.policy = self.policy.trim().to_string();
        if self.policy.chars().count() > MAX_POLICY_NAME
            || self.policy.chars().any(char::is_control)
        {
            return Err(RuleError::new(
                Field::Name,
                format!("策略名称最多 {MAX_POLICY_NAME} 个字符，且不能包含控制字符"),
            ));
        }
        if self.note.chars().count() > MAX_NOTE || self.note.chars().any(char::is_control) {
            return Err(RuleError::new(
                Field::Note,
                format!("备注最多 {MAX_NOTE} 个字符，且不能包含控制字符"),
            ));
        }
        self.notes = self.entry_notes()?;
        Ok(self)
    }

    /// The notes of the entries the lists hold, trimmed and keyed as the
    /// entry writes itself. An empty note, or one of an entry the lists no
    /// longer hold, is left out.
    fn entry_notes(&self) -> Result<BTreeMap<String, String>, RuleError> {
        let field_of: BTreeMap<String, Field> = self
            .refused
            .iter()
            .map(|l| (l.who.to_string(), Field::Refused))
            .chain(
                self.allowed
                    .iter()
                    .map(|l| (l.who.to_string(), Field::Allowed)),
            )
            .collect();
        let mut notes = BTreeMap::new();
        for (who, note) in &self.notes {
            let note = note.trim();
            let Some(who) = who.parse::<Allowed>().ok().map(|who| who.to_string()) else {
                continue;
            };
            let Some(&field) = field_of.get(&who) else {
                continue;
            };
            if note.is_empty() {
                continue;
            }
            if note.chars().count() > MAX_ENTRY_NOTE || note.chars().any(char::is_control) {
                return Err(RuleError::new(
                    field,
                    format!("{who} 的说明最多 {MAX_ENTRY_NOTE} 个字符，且不能包含控制字符"),
                ));
            }
            notes.insert(who, note.to_string());
        }
        Ok(notes)
    }

    /// The note of a list entry, or "".
    pub fn entry_note(&self, listed: &Listed) -> &str {
        self.notes
            .get(&listed.who.to_string())
            .map_or("", String::as_str)
    }

    pub fn operation_bits(&self) -> u16 {
        self.operations.iter().fold(0, |bits, op| bits | op.bit())
    }

    /// A rule that stops nothing: turned off, or letting through every
    /// process its empty block list does not name. The extension does not
    /// watch its path.
    pub fn inert(&self) -> bool {
        self.disabled || (self.others == Others::Allow && self.refused.is_empty())
    }

    /// Whether an entry names an ancestor of the accessor, so that the
    /// decision needs the process tree.
    pub fn uses_tree(&self) -> bool {
        self.refused.iter().chain(&self.allowed).any(|l| l.tree)
    }

    /// The same policy as `other`: the same name (not empty) and the same
    /// settings, whatever the path.
    pub fn same_policy(&self, other: &Rule) -> bool {
        !self.policy.is_empty()
            && self.policy == other.policy
            && self.operations == other.operations
            && self.mode == other.mode
            && self.disabled == other.disabled
            && self.others == other.others
            && self.refused == other.refused
            && self.allowed == other.allowed
            && self.allow_platform_binaries == other.allow_platform_binaries
            && self.note == other.note
            && self.notes == other.notes
    }

    /// A rule of the default policy for `path`, already resolved: every
    /// operation, reading included, of the processes still to be listed.
    pub fn default_for(id: String, path: String) -> Rule {
        Rule {
            id,
            policy: String::new(),
            path,
            scope: Scope::Subtree,
            operations: Operation::ALL.to_vec(),
            mode: Mode::Block,
            disabled: false,
            others: Others::Allow,
            refused: Vec::new(),
            allowed: Vec::new(),
            allow_platform_binaries: false,
            notes: Default::default(),
            note: String::new(),
        }
    }
}

impl From<Allowed> for Listed {
    /// The accessor alone.
    fn from(who: Allowed) -> Listed {
        Listed { who, tree: false }
    }
}

impl fmt::Display for Listed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.tree {
            f.write_str("tree:")?;
        }
        self.who.fmt(f)
    }
}

impl FromStr for Listed {
    type Err = RuleError;

    fn from_str(text: &str) -> Result<Listed, RuleError> {
        let text = text.trim();
        match text.get(..5) {
            Some(prefix) if prefix.eq_ignore_ascii_case("tree:") => Ok(Listed {
                who: text[5..].parse()?,
                tree: true,
            }),
            _ => text.parse::<Allowed>().map(Listed::from),
        }
    }
}

impl TryFrom<String> for Listed {
    type Error = RuleError;

    fn try_from(text: String) -> Result<Listed, RuleError> {
        text.parse()
    }
}

impl From<Listed> for String {
    fn from(listed: Listed) -> String {
        listed.to_string()
    }
}

impl Allowed {
    fn validate(&self) -> Result<(), RuleError> {
        match self {
            Allowed::Team(team) => validate_team(team).map(|_| ()),
            Allowed::Signing { team, id } => {
                if let SigningTeam::Team(team) = team {
                    validate_team(team)?;
                }
                validate_signing_id(id)
            }
            Allowed::Path(path) => validate_absolute(path, Field::Allowed),
            Allowed::CdHash(_) => Ok(()),
        }
    }
}

impl fmt::Display for Allowed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Allowed::Team(team) => write!(f, "team:{team}"),
            Allowed::Signing {
                team: SigningTeam::Platform,
                id,
            } => write!(f, "signing:platform:{id}"),
            Allowed::Signing {
                team: SigningTeam::Team(team),
                id,
            } => write!(f, "signing:{team}:{id}"),
            Allowed::Path(path) => write!(f, "path:{path}"),
            Allowed::CdHash(hash) => {
                f.write_str("cdhash:")?;
                hash.iter().try_for_each(|b| write!(f, "{b:02x}"))
            }
        }
    }
}

impl FromStr for Allowed {
    type Err = RuleError;

    fn from_str(text: &str) -> Result<Allowed, RuleError> {
        let text = text.trim();
        let bad = || {
            RuleError::new(
                Field::Allowed,
                format!(
                    "无法识别 {text:?}：请写 team:团队ID、signing:团队ID:签名标识、signing:platform:签名标识、path:/可执行文件 或 cdhash:40位十六进制"
                ),
            )
        };
        let (kind, rest) = text.split_once(':').ok_or_else(bad)?;
        let allowed = match kind.to_ascii_lowercase().as_str() {
            "team" => Allowed::Team(validate_team(rest)?),
            "signing" => {
                let (team, id) = rest.split_once(':').ok_or_else(bad)?;
                let team = if team.eq_ignore_ascii_case("platform") {
                    SigningTeam::Platform
                } else {
                    SigningTeam::Team(validate_team(team)?)
                };
                Allowed::Signing {
                    team,
                    id: id.to_string(),
                }
            }
            "path" => Allowed::Path(rest.to_string()),
            "cdhash" => Allowed::CdHash(parse_cdhash(rest)?),
            _ => return Err(bad()),
        };
        allowed.validate()?;
        Ok(allowed)
    }
}

impl TryFrom<String> for Allowed {
    type Error = RuleError;

    fn try_from(text: String) -> Result<Allowed, RuleError> {
        text.parse()
    }
}

impl From<Allowed> for String {
    fn from(allowed: Allowed) -> String {
        allowed.to_string()
    }
}

fn validate_id(id: &str) -> Result<(), RuleError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID
        && !id.starts_with("builtin")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(RuleError::new(Field::Id, format!("规则编号 {id:?} 无效")))
    }
}

/// Team identifiers are ten uppercase letters and digits; lowercase input
/// is accepted and stored uppercase.
fn validate_team(team: &str) -> Result<String, RuleError> {
    if team.len() == 10 && team.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(team.to_ascii_uppercase())
    } else {
        Err(RuleError::new(
            Field::Allowed,
            format!("团队 ID {team:?} 应为 10 位字母或数字"),
        ))
    }
}

fn validate_signing_id(id: &str) -> Result<(), RuleError> {
    if !id.is_empty()
        && id.len() <= MAX_SIGNING_ID
        && !id.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        Ok(())
    } else {
        Err(RuleError::new(
            Field::Allowed,
            format!("签名标识 {id:?} 无效"),
        ))
    }
}

fn parse_cdhash(text: &str) -> Result<[u8; 20], RuleError> {
    let bad = || {
        RuleError::new(
            Field::Allowed,
            format!("cdhash {text:?} 应为 40 位十六进制"),
        )
    };
    if text.len() != 40 || !text.is_ascii() {
        return Err(bad());
    }
    let mut hash = [0u8; 20];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| bad())?;
    }
    Ok(hash)
}

/// Absolute and normalized, the way the kernel reports a path: a rule must
/// match what the extension is told name for name.
fn validate_absolute(path: &str, field: Field) -> Result<(), RuleError> {
    let bad = |why: &str| Err(RuleError::new(field, format!("{path:?}：{why}")));
    if path.is_empty() {
        return Err(RuleError::new(field, "请填写路径"));
    }
    if !path.starts_with('/') {
        return bad("必须是以 / 开头的绝对路径");
    }
    if path.len() > MAX_PATH {
        return bad("路径过长");
    }
    if path.chars().any(char::is_control) {
        return bad("不能包含控制字符");
    }
    if path == "/" {
        return bad("不能是根目录");
    }
    if path.ends_with('/') {
        return bad("不能以 / 结尾");
    }
    for component in path[1..].split('/') {
        if component.is_empty() {
            return bad("不能包含连续的 /");
        }
        if component == "." || component == ".." {
            return bad("不能包含 . 或 ..");
        }
    }
    Ok(())
}

/// Refuses rules that would lock the Mac or the user out rather than
/// protect anything. A guard against mistakes, not a security boundary.
fn validate_protected_path(path: &str, mode: Mode) -> Result<(), RuleError> {
    validate_absolute(path, Field::Path)?;
    let refuse = |why: String| Err(RuleError::new(Field::Path, why));
    let depth = path[1..].split('/').count();
    if depth < 2 {
        return refuse(format!("不能保护顶层目录 {path}；请选择其中更具体的位置"));
    }
    // A directory right below /Users is watched by the first characters of
    // its name, which take in every home whose name starts the same way,
    // with its busy Library: the watch of /Users/Shared (by `Sha`) takes in
    // the home of any account whose short name starts with "sha".
    if depth == 2 && within(path, "/Users") {
        return refuse(format!(
            "{path} 直接位于 /Users 下：监视它会连带监视名字开头相同的账户的整个个人目录（包括系统频繁写入的 Library）；请选择其中更具体的位置"
        ));
    }
    if SYSTEM_ROOTS.iter().any(|root| within(path, root))
        && !SYSTEM_EXCEPTIONS.iter().any(|root| within(path, root))
    {
        return refuse(format!("{path} 属于 macOS 系统，不能保护"));
    }
    // The kernel reports everything below each watch prefix to the
    // extension's one synchronous handler, whatever the scope; a prefix
    // that takes in a whole busy tree would put the system's own churn
    // there. A prefix that is a whole directory ends in `/` (a name that
    // starts with a combining mark, or has too many spellings): it takes
    // in a busy tree that is that directory too. A home's `Library` and
    // `Library/Caches` are busy as well, so a whole home cannot be watched.
    let watched = watch_prefixes(path);
    let takes_in = |tree: &str| {
        watched.iter().any(|prefix| {
            starts_with_folded(tree, prefix)
                || prefix
                    .strip_suffix('/')
                    .is_some_and(|dir| tree.eq_ignore_ascii_case(dir))
        })
    };
    let busy = BUSY_TREES
        .iter()
        .map(|tree| tree.to_string())
        .chain(home_busy_trees(path))
        .find(|tree| takes_in(tree));
    if let Some(tree) = busy {
        return refuse(format!(
            "保护 {path} 需要监视系统频繁写入的 {tree} 整体，不能这样设置；请选择其中的具体项目"
        ));
    }
    // Every account's temporary files and caches, which the system writes
    // and cleans all the time. dirhelper cleans an account's temporary
    // directory after making it the process root (chroot), which any rule
    // below would refuse, so the cleaning would fail.
    if within(path, TEMPORARY_TREE) {
        return refuse(format!(
            "{path} 在 {TEMPORARY_TREE} 下：这里是各账户的临时文件和缓存，系统随时写入和清理：阻止规则会让清理失败，记录规则会在每次清理时产生记录；请选择别处"
        ));
    }
    // Rules match paths. A volume other than the startup disk can be
    // unmounted (Endpoint Security has no AUTH_UNMOUNT) and mounted again
    // elsewhere, and its files are then under paths no rule names.
    if mode == Mode::Block && within(path, "/Volumes") {
        return refuse(format!(
            "{path} 在可卸载的宗卷上：把宗卷卸载后装载到别处就能绕过阻止规则；请改为仅记录"
        ));
    }
    Ok(())
}

/// The busy trees of the home a path is in, which apps write all the
/// time: its `Library` and `Library/Caches`. `/Users/Shared` is no home.
fn home_busy_trees(path: &str) -> Vec<String> {
    let mut components = path.split('/').filter(|c| !c.is_empty());
    match (components.next(), components.next()) {
        (Some(users), Some(user))
            if users.eq_ignore_ascii_case("Users") && !user.eq_ignore_ascii_case("Shared") =>
        {
            let home = format!("/{users}/{user}");
            vec![format!("{home}/Library"), format!("{home}/Library/Caches")]
        }
        _ => Vec::new(),
    }
}

/// `path` starts with `prefix`, ASCII case folded.
fn starts_with_folded(path: &str, prefix: &str) -> bool {
    path.len() >= prefix.len()
        && path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn rule(id: &str, path: &str) -> Rule {
        Rule {
            id: id.into(),
            path: path.into(),
            scope: Scope::Subtree,
            operations: vec![Operation::Write, Operation::Delete],
            mode: Mode::Block,
            policy: String::new(),
            disabled: false,
            others: Others::Block,
            allowed: Vec::new(),
            allow_platform_binaries: false,
            notes: Default::default(),
            refused: Vec::new(),
            note: String::new(),
        }
    }

    #[test]
    fn the_stored_format_round_trips_in_canonical_form() {
        let mut first = rule("r1", "/Users/example/Documents/Contracts");
        first.operations = vec![Operation::Rename, Operation::Write, Operation::Rename];
        first.allowed = vec![
            "team:abcde12345".parse().unwrap(),
            "signing:platform:com.apple.mds".parse().unwrap(),
            "team:ABCDE12345".parse().unwrap(),
        ];
        let set = RuleSet::new(7, vec![first]).normalize().unwrap();
        let rule = &set.rules[0];
        assert_eq!(rule.operations, [Operation::Write, Operation::Rename]);
        assert_eq!(
            rule.allowed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["team:ABCDE12345", "signing:platform:com.apple.mds"]
        );
        let bytes = set.to_json();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"format\": \"muster.fileguard.rules\""));
        assert!(text.contains("\"scope\": \"subtree\""));
        // Defaults stay out of the stored form.
        assert!(!text.contains("allow_platform_binaries"));
        assert_eq!(RuleSet::parse(&bytes).unwrap(), set);
    }

    #[test]
    fn unknown_versions_formats_and_fields_are_refused() {
        let mut set = RuleSet::new(1, vec![rule("r1", "/Users/example/Notes")]);
        set.version = 3;
        assert!(
            set.clone()
                .normalize()
                .unwrap_err()
                .message
                .contains("版本 3")
        );
        set.version = FORMAT_VERSION;
        set.format = "other".into();
        assert!(set.normalize().is_err());
        let extra = br#"{"format":"muster.fileguard.rules","version":1,"rules":[],"x":1}"#;
        assert_eq!(RuleSet::parse(extra).unwrap_err().field, Field::Set);
        let op = br#"{"format":"muster.fileguard.rules","version":1,"rules":[{"id":"r1","path":"/Users/example/Notes","operations":["format"]}]}"#;
        assert!(RuleSet::parse(op).is_err());
    }

    /// A set an earlier build stored keeps every rule this build accepts:
    /// only the refused ones are dropped, each described.
    #[test]
    fn a_stored_set_drops_only_the_rules_now_refused() {
        // Stored as an earlier build would have, without today's checks.
        let stored = RuleSet::new(
            4,
            vec![
                rule("r1", "/Users/Shared"),
                rule("r2", "/Users/example/Notes"),
                rule("r2", "/Users/example/Other"),
                rule("r3", "/users/EXAMPLE/notes"),
            ],
        )
        .to_json();
        assert!(RuleSet::parse(&stored).is_err());
        let (set, dropped) = RuleSet::parse_stored(&stored).unwrap();
        assert_eq!(set.revision, 4);
        assert_eq!(
            set.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["r2"]
        );
        assert_eq!(dropped.len(), 3, "{dropped:?}");
        // Each is returned as it was stored, with why.
        let stored_rules = |set: &[u8]| -> Vec<serde_json::Value> {
            serde_json::from_slice::<serde_json::Value>(set).unwrap()["rules"]
                .as_array()
                .unwrap()
                .clone()
        };
        let all = stored_rules(&stored);
        assert_eq!(dropped[0].rule, all[0]);
        assert_eq!(dropped[0].text("id"), "r1");
        assert!(
            dropped[0].reason.contains("直接位于 /Users 下"),
            "{dropped:?}"
        );
        assert_eq!(dropped[1].rule, all[2]);
        assert!(dropped[1].reason.contains("重复"), "{dropped:?}");
        assert_eq!(dropped[2].text("path"), "/users/EXAMPLE/notes");
        assert_eq!(dropped[2].text("note"), "");
        // A rule that cannot be read at all is dropped the same way.
        let odd = br#"{"format":"muster.fileguard.rules","version":1,"rules":[{"id":"r1","path":"/Users/example/Notes","operations":["format"]},{"id":"r2","path":"/Users/example/Other","operations":["write"]}]}"#;
        let (set, dropped) = RuleSet::parse_stored(odd).unwrap();
        assert_eq!(set.rules.len(), 1);
        assert_eq!(set.rules[0].id, "r2");
        assert_eq!(dropped[0].rule, stored_rules(odd)[0]);
        assert!(!dropped[0].reason.is_empty());
        // A set of another format or version is not read at all.
        let mut other = RuleSet::new(1, vec![rule("r1", "/Users/example/Notes")]);
        other.version = 3;
        assert!(RuleSet::parse_stored(&other.to_json()).is_err());
        other.version = FORMAT_VERSION;
        other.format = "other".into();
        assert!(RuleSet::parse_stored(&other.to_json()).is_err());
        assert!(RuleSet::parse_stored(b"{").is_err());
        let extra = br#"{"format":"muster.fileguard.rules","version":1,"rules":[],"x":1}"#;
        assert!(RuleSet::parse_stored(extra).is_err());
    }

    #[test]
    fn paths_must_be_absolute_normalized_and_not_the_system() {
        let check = |path: &str| {
            rule("r1", path)
                .normalize()
                .map(|_| ())
                .map_err(|e| (e.field, e.message))
        };
        assert!(check("/Users/example/Documents").is_ok());
        assert!(check("/usr/local/etc/tool.conf").is_ok());
        for path in [
            "",
            "relative/path",
            "/",
            "/Users",
            "/Users/example/",
            "/Users//example",
            "/Users/example/./x",
            "/Users/example/../other",
            "/Users/example/\nx",
            "/System/Library/Fonts",
            "/usr/bin/true",
            "/USR/lib",
            "/ſystem/Library/Fonts",
            "/private/var/db/x",
            "/private/var",
            "/Library/Caches",
        ] {
            let error = check(path).unwrap_err();
            assert_eq!(error.0, Field::Path, "{path:?}");
        }
        assert!(check(&format!("/Users/example/{}", "x".repeat(MAX_PATH))).is_err());
        // Inside a busy tree is fine, the tree itself is not, whatever the
        // scope: the kernel would report the whole tree either way.
        assert!(check("/private/var/example-data").is_ok());
        let exact = |path: &str| {
            let mut rule = rule("r1", path);
            rule.scope = Scope::Exact;
            rule.normalize()
        };
        assert!(exact("/private/var/example-data").is_ok());
        for path in [
            "/Library/Caches",
            "/private/var",
            "/Library/Cac",
            "/private/tm",
            "/private/var/folders",
            "/private/var/fol",
            // A home's Library and its caches, and the home itself.
            "/Users/example/Library",
            "/Users/example/Lib",
            "/Users/example/library/caches",
            "/Users/example",
        ] {
            let error = exact(path).unwrap_err();
            assert!(
                error.message.contains("频繁写入"),
                "{path}: {}",
                error.message
            );
        }
        assert!(check("/Library/Lo").is_err());
        assert!(check("/Library/PrivilegedHelperTools").is_ok());
        // Spelled over three characters, a launch folder does not take in
        // /Library/Logs.
        assert!(check("/Library/LaunchDaemons").is_ok());
        assert!(check("/Library/ﬁle").is_ok());
        // A name watched through its whole directory: one that starts with
        // a combining mark, or one with more spellings than the watch list
        // takes. Inside a busy tree that is the whole tree.
        let many_marks: String = std::iter::once('o')
            .chain(
                [
                    0x300, 0x301, 0x302, 0x303, 0x304, 0x306, 0x307, 0x308, 0x309, 0x30B, 0x30C,
                    0x30F, 0x311, 0x31B, 0x323, 0x328,
                ]
                .into_iter()
                .filter_map(char::from_u32),
            )
            .collect();
        assert_eq!(
            watch_prefixes(&format!("/private/var/{many_marks}")),
            ["/private/var/"]
        );
        for path in [
            "/private/var/\u{301}cache".to_string(),
            "/private/tmp/\u{308}x".into(),
            "/Library/Caches/\u{301}x".into(),
            "/Library/Application Support/\u{301}x".into(),
            "/private/var/folders/\u{301}x".into(),
            "/Users/example/\u{301}x".into(),
            "/Users/example/Library/\u{301}x".into(),
            "/Users/example/Library/Caches/\u{301}x".into(),
            format!("/private/var/{many_marks}"),
        ] {
            let error = exact(&path).unwrap_err();
            assert!(
                error.message.contains("频繁写入"),
                "{path}: {}",
                error.message
            );
        }
        // Elsewhere the whole directory is watched, which is allowed, and
        // so is anything deeper inside a busy tree.
        assert!(exact("/Users/example/Documents/\u{301}x").is_ok());
        assert!(exact("/private/var/example-data/\u{301}x").is_ok());
        // Nothing in every account's temporary files: dirhelper cleans them
        // from a root set inside, which a rule there would refuse.
        for path in [
            "/private/var/folders/xy/example/T/report",
            "/private/var/folders/xy/example/C/com.example.tool",
            "/private/var/Folders/xy",
        ] {
            for mode in [Mode::Block, Mode::Audit] {
                let error = Rule {
                    mode,
                    ..rule("r1", path)
                }
                .normalize()
                .unwrap_err();
                assert!(
                    error.message.contains("临时文件"),
                    "{path}: {}",
                    error.message
                );
            }
        }
        for path in [
            "/Users/example/Library/Preferences/com.example.tool.plist",
            "/Users/example/Library/Caches/com.example.tool",
            "/Users/example/Library/Keychains",
            "/Users/Shared/Projects",
        ] {
            assert!(check(path).is_ok(), "{path}");
        }
    }

    #[test]
    fn a_volume_that_can_be_unmounted_can_only_be_audited() {
        let mut archive = rule("r1", "/Volumes/Archive/Projects");
        let error = archive.clone().normalize().unwrap_err();
        assert!(error.message.contains("卸载"), "{}", error.message);
        archive.mode = Mode::Audit;
        assert!(archive.normalize().is_ok());
    }

    #[test]
    fn a_whole_home_directory_cannot_be_watched() {
        // Its watch would take in the home's Library, whatever the rule;
        // and the watch of anything right below /Users takes in every home
        // whose name starts the same way: the one of /Users/Shared (by `Sha`) takes
        // in the home of any account whose short name starts with "sha".
        let home = rule("r1", "/Users/example");
        let mut audited = home.clone();
        audited.mode = Mode::Audit;
        let mut exact = home.clone();
        exact.scope = Scope::Exact;
        for rule in [
            home,
            audited,
            exact,
            rule("r1", "/Users/Shared"),
            rule("r1", "/users/shared"),
            rule("r1", "/Users/demo"),
        ] {
            let error = rule.clone().normalize().unwrap_err();
            assert!(
                error.message.contains("直接位于 /Users 下"),
                "{}: {}",
                rule.path,
                error.message
            );
        }
        // Deeper inside the shared folder, or a home, is fine.
        assert!(rule("r1", "/Users/Shared/Projects").normalize().is_ok());
        assert!(rule("r1", "/Users/example/Documents").normalize().is_ok());
        // root's home is a home too.
        for path in [
            "/private/var/root",
            "/private/var/root/Library",
            "/private/var/root/Library/Caches",
        ] {
            let error = rule("r1", path).normalize().unwrap_err();
            assert!(
                error.message.contains("/private/var/root/Library"),
                "{path}: {}",
                error.message
            );
        }
        assert!(
            rule(
                "r1",
                "/private/var/root/Library/Preferences/com.example.tool.plist"
            )
            .normalize()
            .is_ok()
        );
    }

    #[test]
    fn allowed_processes_parse_strictly() {
        for (text, canonical) in [
            ("team:ABCDE12345", "team:ABCDE12345"),
            (" team:abcde12345 ", "team:ABCDE12345"),
            (
                "signing:ABCDE12345:com.example.tool",
                "signing:ABCDE12345:com.example.tool",
            ),
            (
                "signing:Platform:com.apple.cp",
                "signing:platform:com.apple.cp",
            ),
            ("path:/usr/local/bin/tool", "path:/usr/local/bin/tool"),
            (
                "cdhash:00112233445566778899AABBCCDDEEFF00112233",
                "cdhash:00112233445566778899aabbccddeeff00112233",
            ),
        ] {
            let allowed: Allowed = text.parse().unwrap();
            assert_eq!(allowed.to_string(), canonical);
            assert_eq!(canonical.parse::<Allowed>().unwrap(), allowed);
        }
        for text in [
            "",
            "com.example.tool",
            "signing:com.example.tool",
            "signing::com.example.tool",
            "signing:ABCDE12345:",
            "signing:ABCDE12345:has space",
            "team:ABC",
            "team:ABCDE1234!",
            "path:relative/tool",
            "path:/",
            "cdhash:0011",
            "cdhash:zz112233445566778899aabbccddeeff00112233",
            "pid:42",
        ] {
            let error = text.parse::<Allowed>().unwrap_err();
            assert_eq!(error.field, Field::Allowed, "{text:?}");
        }
    }

    #[test]
    fn sets_refuse_duplicates_and_size_limits() {
        let a = rule("r1", "/Users/example/Notes");
        let mut b = rule("r1", "/Users/example/Other");
        assert_eq!(
            RuleSet::new(0, vec![a.clone(), b.clone()])
                .normalize()
                .unwrap_err()
                .field,
            Field::Id
        );
        b.id = "r2".into();
        b.path = "/users/EXAMPLE/notes".into();
        assert_eq!(
            RuleSet::new(0, vec![a.clone(), b.clone()])
                .normalize()
                .unwrap_err()
                .field,
            Field::Path
        );
        // The same entry in another spelling is the same path.
        b.path = "/Users/example/Noteſ".into();
        assert_eq!(
            RuleSet::new(0, vec![a.clone(), b.clone()])
                .normalize()
                .unwrap_err()
                .field,
            Field::Path
        );
        b.scope = Scope::Exact;
        assert!(RuleSet::new(0, vec![a.clone(), b]).normalize().is_ok());

        let many = (0..=MAX_RULES)
            .map(|i| rule(&format!("r{i}"), &format!("/Users/example/n{i}")))
            .collect();
        assert!(RuleSet::new(0, many).normalize().is_err());

        let mut crowded = a.clone();
        crowded.allowed = (0..=MAX_ALLOWED)
            .map(|i| Listed::from(Allowed::Path(format!("/usr/local/bin/t{i}"))))
            .collect();
        assert_eq!(crowded.normalize().unwrap_err().field, Field::Allowed);

        let mut none = a.clone();
        none.operations.clear();
        assert_eq!(none.normalize().unwrap_err().field, Field::Operations);
        // Every rule refuses mounts and new roots; they are not something
        // to choose.
        for op in [Operation::Mount, Operation::Chroot] {
            let mut chosen = a.clone();
            chosen.operations.push(op);
            assert_eq!(chosen.normalize().unwrap_err().field, Field::Operations);
        }

        for id in ["", "builtin-x", "has space", &"x".repeat(MAX_ID + 1)] {
            let mut bad = a.clone();
            bad.id = id.into();
            assert_eq!(bad.normalize().unwrap_err().field, Field::Id, "{id:?}");
        }
        let mut noted = a;
        noted.note = "x".repeat(MAX_NOTE + 1);
        assert_eq!(noted.normalize().unwrap_err().field, Field::Note);
    }

    #[test]
    fn new_identifiers_fill_the_first_gap() {
        let rules = vec![
            rule("r1", "/Users/example/a"),
            rule("r3", "/Users/example/b"),
        ];
        assert_eq!(RuleSet::next_id(&rules), "r2");
        assert_eq!(RuleSet::next_id(&[]), "r1");
    }

    #[test]
    fn operation_keys_and_bits_are_stable() {
        let keys: Vec<_> = Operation::ALL.iter().map(|op| op.key()).collect();
        assert_eq!(
            keys,
            [
                "read", "write", "truncate", "create", "delete", "rename", "link", "clone",
                "exchange", "extattr", "acl", "mode", "owner", "flags"
            ]
        );
        for op in Operation::ALL {
            assert_eq!(Operation::from_key(op.key()), Some(op));
            assert_eq!(
                serde_json::to_string(&op).unwrap(),
                format!("\"{}\"", op.key())
            );
        }
        assert_eq!(Operation::Read.bit(), 1);
        assert_eq!(Operation::Flags.bit(), 1 << 13);
        // Records name mounts and new roots; rules cannot choose them.
        assert_eq!(Operation::Mount.bit(), 1 << 14);
        assert_eq!(Operation::Chroot.bit(), 1 << 15);
        for (op, key) in [(Operation::Mount, "mount"), (Operation::Chroot, "chroot")] {
            assert_eq!(serde_json::to_string(&op).unwrap(), format!("\"{key}\""));
            assert_eq!(Operation::from_key(key), None);
        }
        assert_eq!(Operation::from_bits(u16::MAX).count(), Operation::ALL.len());
        let bits = Operation::Write.bit() | Operation::Owner.bit();
        assert_eq!(
            Operation::from_bits(bits).collect::<Vec<_>>(),
            [Operation::Write, Operation::Owner]
        );
    }

    #[test]
    fn list_entries_keep_a_note_of_their_own() {
        let typed = Rule {
            refused: vec!["tree:team:ZZZZZ99999".parse().unwrap()],
            allowed: vec![
                "tree:team:ABCDE12345".parse().unwrap(),
                "path:/usr/libexec/sshd-session".parse().unwrap(),
            ],
            notes: [
                // Keyed as typed: case and scope do not matter.
                ("team:abcde12345", "  ChatGPT "),
                ("team:ZZZZZ99999", "Helper"),
                ("path:/usr/libexec/sshd-session", " "),
                // No longer listed, or no entry at all.
                ("team:QQQQQ11111", "Gone"),
                ("not an entry", "Ignored"),
            ]
            .into_iter()
            .map(|(who, note)| (who.to_string(), note.to_string()))
            .collect(),
            ..rule("r1", "/Users/example/.claude")
        };
        let rule = typed.clone().normalize().unwrap();
        assert_eq!(
            rule.notes
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
            [
                ("team:ABCDE12345", "ChatGPT"),
                ("team:ZZZZZ99999", "Helper")
            ]
        );
        assert_eq!(rule.entry_note(&rule.allowed[0]), "ChatGPT");
        assert_eq!(rule.entry_note(&rule.allowed[1]), "");
        assert_eq!(rule.entry_note(&rule.refused[0]), "Helper");

        // Stored beside the lists, and only when there is one.
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(json["notes"]["team:ABCDE12345"], "ChatGPT");
        let plain = Rule {
            notes: BTreeMap::new(),
            ..rule.clone()
        };
        assert!(serde_json::to_value(&plain).unwrap().get("notes").is_none());
        // A policy's paths share their notes.
        assert!(!rule.same_policy(&Rule {
            policy: "P".into(),
            ..plain.clone()
        }));
        let named = Rule {
            policy: "P".into(),
            ..rule.clone()
        };
        assert!(named.same_policy(&Rule {
            id: "r2".into(),
            ..named.clone()
        }));
        assert!(!named.same_policy(&Rule {
            policy: "P".into(),
            ..plain
        }));

        // Too long for a note, or a line break: the list it is in says so.
        for (who, field) in [
            ("team:ABCDE12345", Field::Allowed),
            ("team:ZZZZZ99999", Field::Refused),
        ] {
            let mut long = typed.clone();
            long.notes
                .insert(who.into(), "x".repeat(MAX_ENTRY_NOTE + 1));
            assert_eq!(long.normalize().unwrap_err().field, field);
        }
        let mut broken = typed;
        broken
            .notes
            .insert("team:ABCDE12345".into(), "Chat\nGPT".into());
        assert_eq!(broken.normalize().unwrap_err().field, Field::Allowed);
    }

    #[test]
    fn a_rule_keeps_a_block_list_and_an_allow_list() {
        let mut agents = Rule {
            refused: vec![
                "tree:team:zzzzz99999".parse().unwrap(),
                "team:ABCDE12345".parse().unwrap(),
                "TREE:team:ZZZZZ99999".parse().unwrap(),
            ],
            allowed: vec!["tree:path:/usr/libexec/sshd-session".parse().unwrap()],
            allow_platform_binaries: true,
            policy: "  Agents ".into(),
            ..rule("r1", "/Users/example/.claude")
        };
        let normalized = agents.clone().normalize().unwrap();
        assert_eq!(
            normalized.refused,
            [
                Listed::from(Allowed::Team("ABCDE12345".into())),
                Listed {
                    who: Allowed::Team("ZZZZZ99999".into()),
                    tree: true
                },
            ]
        );
        assert_eq!(normalized.policy, "Agents");
        assert!(normalized.uses_tree());
        // One identity in both lists is a mistake, said where it is.
        agents.allowed = vec!["team:ABCDE12345".parse().unwrap()];
        assert_eq!(
            agents.clone().normalize().unwrap_err().field,
            Field::Allowed
        );
        // A tree entry and an accessor entry of one identity are two entries.
        agents.allowed = vec!["tree:team:ABCDE12345".parse().unwrap()];
        assert!(agents.clone().normalize().is_ok());
        agents.refused = (0..=MAX_ALLOWED)
            .map(|i| Listed::from(Allowed::Path(format!("/usr/local/bin/t{i}"))))
            .collect();
        assert_eq!(agents.normalize().unwrap_err().field, Field::Refused);
        assert!("tree:".parse::<Listed>().is_err());
        assert!("tree:tree:team:ABCDE12345".parse::<Listed>().is_err());
    }

    #[test]
    fn a_set_of_version_one_reads_as_the_same_rules() {
        let v1 = br#"{"format":"muster.fileguard.rules","version":1,"revision":5,"rules":[
            {"id":"a","path":"/Users/example/.claude","operations":["read","write"],
             "refused":["team:ZZZZZ99999"]},
            {"id":"b","path":"/Users/example/Ledger","operations":["delete"],
             "allowed":["team:ABCDE12345"],"allow_platform_binaries":true},
            {"id":"c","path":"/Users/example/.codex","operations":["write"],"refused":[]}
        ]}"#;
        let set = RuleSet::parse(v1).unwrap();
        assert_eq!(set.version, FORMAT_VERSION);
        assert_eq!(set.revision, 5);
        let [a, b, c] = &set.rules[..] else {
            panic!("three rules")
        };
        assert_eq!(a.others, Others::Allow);
        assert_eq!(a.refused[0].to_string(), "team:ZZZZZ99999");
        assert_eq!(b.others, Others::Block);
        assert_eq!(b.allowed[0].to_string(), "team:ABCDE12345");
        assert!(b.allow_platform_binaries);
        assert!(c.inert());
        // Written again, it is version 2 and reads the same.
        assert_eq!(RuleSet::parse(&set.to_json()).unwrap(), set);
        let (stored, dropped) = RuleSet::parse_stored(v1).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(stored, set);
        // A version 2 field in a version 1 set is not read.
        let mixed = br#"{"format":"muster.fileguard.rules","version":1,"rules":[
            {"id":"a","path":"/Users/example/.claude","operations":["write"],"others":"allow"}]}"#;
        assert!(RuleSet::parse(mixed).is_err());
    }

    #[test]
    fn the_default_rules_list_nobody_yet_and_survive_a_round_trip() {
        let default = Rule::default_for("r1".into(), "/Users/example/.claude".into());
        assert!(default.inert());
        let set = RuleSet::new(1, vec![default]).normalize().unwrap();
        let json = String::from_utf8(set.to_json()).unwrap();
        assert!(json.contains("\"others\": \"allow\""));
        assert!(!json.contains("refused"));
        assert_eq!(RuleSet::parse(json.as_bytes()).unwrap(), set);
        // A rule that stops everyone but its allow list says so.
        let plain = RuleSet::new(1, vec![rule("r1", "/Users/example/Contracts")]).to_json();
        assert!(
            String::from_utf8(plain)
                .unwrap()
                .contains("\"others\": \"block\"")
        );
        // Turned off, a rule stops nothing.
        let off = Rule {
            disabled: true,
            ..rule("r1", "/Users/example/Contracts")
        };
        assert!(off.inert());
    }
}
