//! The compiled rule set and the decision the extension asks for every
//! Endpoint Security authorization event it receives.
//!
//! [`Compiled::evaluate`] runs inside the kernel's deadline: it allocates
//! nothing, takes no lock and does no I/O. Matching is by path component and
//! ASCII case-insensitive, because the default macOS volume is; names that
//! differ only in non-ASCII case or Unicode normalization are not folded.

use serde::{Deserialize, Serialize};

use crate::rules::{Allowed, Mode, Operation, RuleSet, Scope, SigningTeam};

/// Darwin's open file flags as the kernel reports them (`fflag`).
pub const FREAD: i32 = 0x1;
pub const FWRITE: i32 = 0x2;
/// A process's code-signing flags (`<kern/cs_blobs.h>`). Its signing
/// identity counts only while its signature is valid, it is signed, and no
/// debugger may have changed its code.
pub const CS_VALID: u32 = 0x0000_0001;
pub const CS_DEBUGGED: u32 = 0x1000_0000;
pub const CS_SIGNED: u32 = 0x2000_0000;

/// The Endpoint Security authorization events the extension subscribes to,
/// numbered for the C ABI (not Apple's `es_event_type_t` values).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum EventKind {
    Open = 1,
    Unlink = 2,
    Rename = 3,
    Truncate = 4,
    Link = 5,
    Create = 6,
    Clone = 7,
    CopyFile = 8,
    ExchangeData = 9,
    SetExtattr = 10,
    DeleteExtattr = 11,
    SetAcl = 12,
    SetMode = 13,
    SetOwner = 14,
    SetFlags = 15,
    SetAttrlist = 16,
}

impl EventKind {
    pub const ALL: [EventKind; 16] = [
        EventKind::Open,
        EventKind::Unlink,
        EventKind::Rename,
        EventKind::Truncate,
        EventKind::Link,
        EventKind::Create,
        EventKind::Clone,
        EventKind::CopyFile,
        EventKind::ExchangeData,
        EventKind::SetExtattr,
        EventKind::DeleteExtattr,
        EventKind::SetAcl,
        EventKind::SetMode,
        EventKind::SetOwner,
        EventKind::SetFlags,
        EventKind::SetAttrlist,
    ];

    pub fn from_raw(raw: u32) -> Option<EventKind> {
        EventKind::ALL.into_iter().find(|kind| *kind as u32 == raw)
    }
}

/// Which file of an event a target is: the one acted on, or where the
/// result goes (rename, link, clone and copy destinations, a created file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Source,
    Destination,
}

/// One file an event names. An existing file is its real path; a name that
/// does not exist yet is its directory's real path plus the new name.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    pub path: &'a [u8],
    pub name: &'a [u8],
    pub role: Role,
    /// The kernel cut the path at its limit.
    pub truncated: bool,
}

impl<'a> Target<'a> {
    pub fn file(path: &'a [u8], role: Role) -> Target<'a> {
        Target {
            path,
            name: b"",
            role,
            truncated: false,
        }
    }

    pub fn new_name(dir: &'a [u8], name: &'a [u8]) -> Target<'a> {
        Target {
            path: dir,
            name,
            role: Role::Destination,
            truncated: false,
        }
    }
}

/// The process that caused an event, as the kernel describes it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Process<'a> {
    pub executable: &'a [u8],
    pub signing_id: &'a [u8],
    pub team_id: &'a [u8],
    pub cdhash: Option<&'a [u8; 20]>,
    pub codesigning_flags: u32,
    pub platform_binary: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    pub kind: EventKind,
    /// `fflag` of an open; ignored otherwise.
    pub open_flags: i32,
    pub process: Process<'a>,
    pub targets: &'a [Target<'a>],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny,
    /// An audit-only rule objected: allowed, and recorded.
    Audit,
}

/// The answer for one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub decision: Decision,
    /// The kernel may reuse this answer for the same executable and file.
    /// Only when no rule looked at the process at all, so neither a later
    /// change of its signature state nor another of its operations can be
    /// answered from the cache.
    pub cache: bool,
    /// For an open: the flags the kernel may grant (0 denies).
    pub authorized_flags: u32,
    /// The operation and the rule (index into the compiled set) that
    /// objected, and which target it objected to.
    pub operation: Option<Operation>,
    pub rule: Option<usize>,
    pub target: usize,
}

impl Verdict {
    /// What the extension answers when it cannot decide: missed deadline,
    /// internal error, unknown event. File protection fails open (ADR 0378).
    pub const FAIL_OPEN: Verdict = Verdict {
        decision: Decision::Allow,
        cache: false,
        authorized_flags: u32::MAX,
        operation: None,
        rule: None,
        target: 0,
    };
}

/// What the extension must watch so the kernel delivers exactly the events
/// a rule may care about (Endpoint Security target-path mute inversion).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MuteTarget {
    pub path: String,
    pub kind: MuteKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuteKind {
    /// Every subscribed event whose target path starts with these bytes.
    Prefix,
    /// Only renames of exactly this path: a directory above a protected
    /// path, moving which would move the protected path out of its rule.
    RenameLiteral,
}

#[derive(Clone, Debug)]
struct CompiledRule {
    id: String,
    path: Box<[u8]>,
    subtree: bool,
    ops: u16,
    block: bool,
    allowed: Box<[Allowed]>,
    allow_platform: bool,
}

/// A validated rule set ready for the hot path.
#[derive(Clone, Debug, Default)]
pub struct Compiled {
    rules: Vec<CompiledRule>,
    revision: u64,
    targets: Vec<MuteTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Relation {
    None,
    /// The target is the rule's path or, for a subtree rule, below it.
    Covered,
    /// The target is a directory above the rule's path.
    Ancestor,
}

impl Compiled {
    /// `set` must come from [`RuleSet::parse`] or [`RuleSet::normalize`].
    /// `reserved` are directories no process may change whatever the rules
    /// say: the extension's own storage (it is itself muted, so its own
    /// writes are never seen).
    pub fn new(set: &RuleSet, reserved: &[&str]) -> Compiled {
        let mut rules: Vec<CompiledRule> = set
            .rules
            .iter()
            .map(|rule| CompiledRule {
                id: rule.id.clone(),
                path: rule.path.as_bytes().into(),
                subtree: rule.scope == Scope::Subtree,
                ops: rule.operation_bits(),
                block: rule.mode == Mode::Block,
                allowed: rule.allowed.clone().into_boxed_slice(),
                allow_platform: rule.allow_platform_binaries,
            })
            .collect();
        let changes = Operation::ALL
            .into_iter()
            .filter(|op| *op != Operation::Read)
            .fold(0, |bits, op| bits | op.bit());
        for path in reserved {
            rules.push(CompiledRule {
                id: format!("builtin:{path}"),
                path: path.as_bytes().into(),
                subtree: true,
                ops: changes,
                block: true,
                allowed: Box::new([]),
                allow_platform: false,
            });
        }
        let mut targets = Vec::new();
        for rule in &rules {
            let path = String::from_utf8_lossy(&rule.path).into_owned();
            let parent = path.rfind('/').map(|at| &path[..at]).unwrap_or("");
            targets.push(MuteTarget {
                path: if rule.subtree {
                    path.clone()
                } else {
                    // The directory's whole content: a new name in another
                    // ASCII case is still this file on a case-insensitive
                    // volume, and only evaluate() folds case.
                    format!("{parent}/")
                },
                kind: MuteKind::Prefix,
            });
            for (at, _) in path.match_indices('/').skip(1) {
                targets.push(MuteTarget {
                    path: path[..at].to_string(),
                    kind: MuteKind::RenameLiteral,
                });
            }
        }
        targets.sort();
        targets.dedup();
        Compiled {
            rules,
            revision: set.revision,
            targets,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn targets(&self) -> &[MuteTarget] {
        &self.targets
    }

    pub fn rule_id(&self, index: usize) -> &str {
        self.rules.get(index).map(|r| r.id.as_str()).unwrap_or("")
    }

    /// The one decision: the strictest objection of any rule to any target
    /// of the event. A rule objects when it covers the target (or, for a
    /// rename, a directory above its path), covers one of the operations
    /// the event performs on that target, and the process is not one it
    /// allows. Block beats audit beats allow.
    pub fn evaluate(&self, event: &Event) -> Verdict {
        let trusted = signature_trusted(&event.process);
        let mut verdict = Verdict {
            cache: true,
            ..Verdict::FAIL_OPEN
        };
        let mut process_mattered = false;
        for (target_index, target) in event.targets.iter().enumerate() {
            let path = Joined::new(target);
            let performed = operations_for(event.kind, target, event.open_flags);
            for (rule_index, rule) in self.rules.iter().enumerate() {
                let watched = match rule.relation(&path, target.truncated) {
                    Relation::None => continue,
                    // An open is cached for the file, so any open this
                    // rule watches makes the process matter, not only the
                    // one asked for now.
                    Relation::Covered if event.kind == EventKind::Open => {
                        rule.ops & (Operation::Read.bit() | Operation::Write.bit())
                    }
                    Relation::Covered => rule.ops & performed,
                    Relation::Ancestor if event.kind == EventKind::Rename => {
                        rule.ops & Operation::Rename.bit()
                    }
                    Relation::Ancestor => 0,
                };
                if watched == 0 {
                    continue;
                }
                process_mattered = true;
                let objected = watched & performed;
                if objected == 0 || rule.allows(&event.process, trusted) {
                    continue;
                }
                let decision = if rule.block {
                    Decision::Deny
                } else {
                    Decision::Audit
                };
                if rank(decision) > rank(verdict.decision) {
                    verdict.decision = decision;
                    verdict.operation = Some(reported(objected));
                    verdict.rule = Some(rule_index);
                    verdict.target = target_index;
                }
            }
        }
        verdict.cache = verdict.decision == Decision::Allow && !process_mattered;
        if verdict.decision == Decision::Deny {
            verdict.authorized_flags = 0;
        }
        verdict
    }
}

impl CompiledRule {
    fn relation(&self, path: &Joined, truncated: bool) -> Relation {
        let root = &self.path[..];
        if path.starts_with(root) {
            if path.len() == root.len() {
                // A cut path that ends exactly here continues somewhere
                // below or beside: a subtree rule takes it.
                return match (truncated, self.subtree) {
                    (false, _) | (true, true) => Relation::Covered,
                    (true, false) => Relation::None,
                };
            }
            if self.subtree && path.byte(root.len()) == b'/' {
                return Relation::Covered;
            }
            return Relation::None;
        }
        if !truncated
            && path.len() > 1
            && path.len() < root.len()
            && root[path.len()] == b'/'
            && path.is_prefix_of(root)
        {
            return Relation::Ancestor;
        }
        Relation::None
    }

    fn allows(&self, process: &Process, trusted: bool) -> bool {
        if self.allow_platform && trusted && process.platform_binary {
            return true;
        }
        self.allowed.iter().any(|allowed| match allowed {
            Allowed::Path(path) => path.as_bytes().eq_ignore_ascii_case(process.executable),
            Allowed::Team(team) => {
                trusted && !process.platform_binary && process.team_id == team.as_bytes()
            }
            Allowed::Signing {
                team: SigningTeam::Platform,
                id,
            } => trusted && process.platform_binary && process.signing_id == id.as_bytes(),
            Allowed::Signing {
                team: SigningTeam::Team(team),
                id,
            } => {
                trusted
                    && !process.platform_binary
                    && process.team_id == team.as_bytes()
                    && process.signing_id == id.as_bytes()
            }
            Allowed::CdHash(hash) => trusted && process.cdhash == Some(hash),
        })
    }
}

fn signature_trusted(process: &Process) -> bool {
    let flags = process.codesigning_flags;
    flags & (CS_VALID | CS_SIGNED) == (CS_VALID | CS_SIGNED) && flags & CS_DEBUGGED == 0
}

fn rank(decision: Decision) -> u8 {
    match decision {
        Decision::Allow => 0,
        Decision::Audit => 1,
        Decision::Deny => 2,
    }
}

/// The operation to name in a record: a change before a read.
fn reported(bits: u16) -> Operation {
    Operation::from_bits(bits & !Operation::Read.bit())
        .next()
        .unwrap_or(Operation::Read)
}

/// What an event does to one of its targets. Events that act on a file's
/// content imply the content operations too, so protecting "write" also
/// stops truncation and exchange, and protecting "read" stops cloning.
fn operations_for(kind: EventKind, target: &Target, open_flags: i32) -> u16 {
    use Operation as O;
    let new = !target.name.is_empty();
    let destination = target.role == Role::Destination;
    match kind {
        EventKind::Open => {
            let mut bits = 0;
            if open_flags & FWRITE != 0 {
                bits |= O::Write.bit();
            }
            if open_flags & FREAD != 0 || open_flags & FWRITE == 0 {
                bits |= O::Read.bit();
            }
            bits
        }
        EventKind::Unlink => O::Delete.bit(),
        EventKind::Rename if !destination => O::Rename.bit(),
        EventKind::Rename if new => O::Rename.bit() | O::Create.bit(),
        EventKind::Rename => O::Rename.bit() | O::Delete.bit(),
        EventKind::Truncate => O::Truncate.bit() | O::Write.bit(),
        EventKind::Link if destination => O::Link.bit() | O::Create.bit(),
        EventKind::Link => O::Link.bit(),
        EventKind::Create if new => O::Create.bit(),
        EventKind::Create => O::Create.bit() | O::Write.bit(),
        EventKind::Clone | EventKind::CopyFile if !destination => O::Clone.bit() | O::Read.bit(),
        EventKind::Clone | EventKind::CopyFile if new => O::Clone.bit() | O::Create.bit(),
        EventKind::Clone | EventKind::CopyFile => O::Clone.bit() | O::Write.bit(),
        EventKind::ExchangeData => O::Exchange.bit() | O::Write.bit(),
        EventKind::SetExtattr | EventKind::DeleteExtattr => O::Extattr.bit(),
        EventKind::SetAcl => O::Acl.bit(),
        EventKind::SetMode => O::Mode.bit(),
        EventKind::SetOwner => O::Owner.bit(),
        EventKind::SetFlags => O::Flags.bit(),
        // setattrlist(2) can change any of them; which it does is in the
        // attribute list, read conservatively as all three.
        EventKind::SetAttrlist => O::Mode.bit() | O::Owner.bit() | O::Flags.bit(),
    }
}

/// A target's full path without building it: directory, separator, name.
struct Joined<'a> {
    head: &'a [u8],
    separator: &'static [u8],
    tail: &'a [u8],
}

impl<'a> Joined<'a> {
    fn new(target: &Target<'a>) -> Joined<'a> {
        let separator: &'static [u8] = if target.name.is_empty() || target.path.ends_with(b"/") {
            b""
        } else {
            b"/"
        };
        Joined {
            head: target.path,
            separator,
            tail: target.name,
        }
    }

    fn len(&self) -> usize {
        self.head.len() + self.separator.len() + self.tail.len()
    }

    fn byte(&self, index: usize) -> u8 {
        if index < self.head.len() {
            return self.head[index];
        }
        let index = index - self.head.len();
        if index < self.separator.len() {
            return self.separator[index];
        }
        self.tail[index - self.separator.len()]
    }

    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.head
            .iter()
            .chain(self.separator)
            .chain(self.tail)
            .copied()
    }

    fn starts_with(&self, prefix: &[u8]) -> bool {
        prefix.len() <= self.len()
            && self
                .bytes()
                .zip(prefix)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    }

    fn is_prefix_of(&self, whole: &[u8]) -> bool {
        self.len() <= whole.len()
            && self
                .bytes()
                .zip(whole)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rule;

    const TEAM: &[u8] = b"ABCDE12345";
    const SIGNED: u32 = CS_VALID | CS_SIGNED;

    fn rule(id: &str, path: &str, scope: Scope, ops: &[Operation]) -> Rule {
        Rule {
            id: id.into(),
            path: path.into(),
            scope,
            operations: ops.to_vec(),
            mode: Mode::Block,
            allowed: Vec::new(),
            allow_platform_binaries: false,
            note: String::new(),
        }
    }

    fn compile(rules: Vec<Rule>) -> Compiled {
        Compiled::new(&RuleSet::new(3, rules).normalize().unwrap(), &[])
    }

    fn tool() -> Process<'static> {
        Process {
            executable: b"/usr/local/bin/tool",
            signing_id: b"com.example.tool",
            team_id: TEAM,
            cdhash: None,
            codesigning_flags: SIGNED,
            platform_binary: false,
        }
    }

    fn shell_rm() -> Process<'static> {
        Process {
            executable: b"/bin/rm",
            signing_id: b"com.apple.rm",
            team_id: b"",
            cdhash: None,
            codesigning_flags: SIGNED,
            platform_binary: true,
        }
    }

    fn eval(
        compiled: &Compiled,
        kind: EventKind,
        flags: i32,
        process: Process,
        targets: &[Target],
    ) -> Verdict {
        compiled.evaluate(&Event {
            kind,
            open_flags: flags,
            process,
            targets,
        })
    }

    fn file(path: &'static str) -> Target<'static> {
        Target::file(path.as_bytes(), Role::Source)
    }

    #[test]
    fn a_subtree_rule_covers_its_root_and_below_but_not_siblings() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Contracts",
            Scope::Subtree,
            &[Operation::Delete],
        )]);
        let unlink = |path: &'static str| eval(&rules, EventKind::Unlink, 0, tool(), &[file(path)]);
        assert_eq!(unlink("/Users/example/Contracts").decision, Decision::Deny);
        assert_eq!(
            unlink("/Users/example/Contracts/2026/a.pdf").decision,
            Decision::Deny
        );
        // ASCII case folds, siblings with the same prefix do not match.
        assert_eq!(
            unlink("/users/EXAMPLE/contracts/a.pdf").decision,
            Decision::Deny
        );
        let sibling = unlink("/Users/example/ContractsOld/a.pdf");
        assert_eq!(sibling.decision, Decision::Allow);
        assert!(sibling.cache);
        assert_eq!(unlink("/Users/example").decision, Decision::Allow);
        let denied = unlink("/Users/example/Contracts/a.pdf");
        assert_eq!(denied.operation, Some(Operation::Delete));
        assert_eq!(rules.rule_id(denied.rule.unwrap()), "r1");
        assert!(!denied.cache);
    }

    #[test]
    fn an_exact_rule_covers_only_its_path() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/.ssh/id_ed25519",
            Scope::Exact,
            &[Operation::Write, Operation::Delete],
        )]);
        let unlink =
            |path: &'static str| eval(&rules, EventKind::Unlink, 0, tool(), &[file(path)]).decision;
        assert_eq!(unlink("/Users/example/.ssh/id_ed25519"), Decision::Deny);
        assert_eq!(
            unlink("/Users/example/.ssh/id_ed25519.pub"),
            Decision::Allow
        );
        assert_eq!(unlink("/Users/example/.ssh/id_ed25519/x"), Decision::Allow);
    }

    #[test]
    fn opens_are_judged_by_their_flags_and_cached_only_when_no_rule_looks() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Ledger",
            Scope::Subtree,
            &[Operation::Write],
        )]);
        let open = |flags| {
            eval(
                &rules,
                EventKind::Open,
                flags,
                tool(),
                &[file("/Users/example/Ledger/2026.csv")],
            )
        };
        let read = open(FREAD);
        assert_eq!(read.decision, Decision::Allow);
        // A cached read answer would also answer a later write.
        assert!(!read.cache);
        assert_eq!(read.authorized_flags, u32::MAX);
        let write = open(FREAD | FWRITE);
        assert_eq!(write.decision, Decision::Deny);
        assert_eq!(write.authorized_flags, 0);
        assert_eq!(write.operation, Some(Operation::Write));
        assert_eq!(open(FWRITE).decision, Decision::Deny);
        let elsewhere = eval(
            &rules,
            EventKind::Open,
            FWRITE,
            tool(),
            &[file("/Users/example/Notes.txt")],
        );
        assert_eq!(elsewhere.decision, Decision::Allow);
        assert!(elsewhere.cache);

        let secret = compile(vec![rule(
            "r1",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let target = [file("/Users/example/Secret/key.txt")];
        assert_eq!(
            eval(&secret, EventKind::Open, FREAD, tool(), &target).decision,
            Decision::Deny
        );
        assert_eq!(
            eval(&secret, EventKind::Open, 0, tool(), &target).decision,
            Decision::Deny
        );
        // A write-only open reads nothing.
        assert_eq!(
            eval(&secret, EventKind::Open, FWRITE, tool(), &target).decision,
            Decision::Allow
        );
        // Cloning reads the content without opening it.
        let clone = [
            file("/Users/example/Secret/key.txt"),
            Target::new_name(b"/private/tmp", b"copy"),
        ];
        let verdict = eval(&secret, EventKind::Clone, 0, tool(), &clone);
        assert_eq!(verdict.decision, Decision::Deny);
        assert_eq!(verdict.operation, Some(Operation::Read));
    }

    #[test]
    fn every_event_maps_to_its_operations() {
        use EventKind as E;
        use Operation as O;
        let protected = "/Users/example/Vault";
        let inside: &'static [u8] = b"/Users/example/Vault/a";
        let source = Target::file(inside, Role::Source);
        let existing = Target::file(inside, Role::Destination);
        let fresh = Target::new_name(b"/Users/example/Vault", b"b");
        let outside_new = Target::new_name(b"/Users/example", b"c");
        let cases: &[(E, &[Target], O)] = &[
            (E::Unlink, &[source], O::Delete),
            (E::Rename, &[source, outside_new], O::Rename),
            (E::Rename, &[file("/Users/example/x"), existing], O::Delete),
            (E::Rename, &[file("/Users/example/x"), fresh], O::Create),
            (E::Truncate, &[source], O::Truncate),
            (E::Truncate, &[source], O::Write),
            (E::Link, &[source, outside_new], O::Link),
            (E::Link, &[file("/Users/example/x"), fresh], O::Create),
            (E::Create, &[fresh], O::Create),
            (E::Create, &[existing], O::Write),
            (E::Clone, &[file("/Users/example/x"), fresh], O::Clone),
            (E::CopyFile, &[file("/Users/example/x"), existing], O::Write),
            (E::CopyFile, &[source, outside_new], O::Clone),
            (
                E::ExchangeData,
                &[file("/Users/example/x"), source],
                O::Exchange,
            ),
            (
                E::ExchangeData,
                &[source, file("/Users/example/x")],
                O::Write,
            ),
            (E::SetExtattr, &[source], O::Extattr),
            (E::DeleteExtattr, &[source], O::Extattr),
            (E::SetAcl, &[source], O::Acl),
            (E::SetMode, &[source], O::Mode),
            (E::SetOwner, &[source], O::Owner),
            (E::SetFlags, &[source], O::Flags),
            (E::SetAttrlist, &[source], O::Mode),
            (E::SetAttrlist, &[source], O::Owner),
            (E::SetAttrlist, &[source], O::Flags),
        ];
        for (kind, targets, op) in cases {
            let only = compile(vec![rule("r1", protected, Scope::Subtree, &[*op])]);
            let verdict = eval(&only, *kind, 0, tool(), targets);
            assert_eq!(verdict.decision, Decision::Deny, "{kind:?} under {op:?}");
            let others: Vec<O> = O::ALL
                .into_iter()
                .filter(|o| {
                    let bits = operations_for(*kind, &targets[verdict.target], 0);
                    bits & o.bit() == 0
                })
                .collect();
            if !others.is_empty() {
                let unrelated = compile(vec![rule("r1", protected, Scope::Subtree, &others)]);
                assert_eq!(
                    eval(&unrelated, *kind, 0, tool(), targets).decision,
                    Decision::Allow,
                    "{kind:?} with only unrelated operations"
                );
            }
        }
    }

    #[test]
    fn moving_a_directory_above_a_protected_path_is_a_rename_of_it() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Projects/Keep",
            Scope::Subtree,
            &[Operation::Rename],
        )]);
        let rename = |from: &'static str| {
            eval(
                &rules,
                EventKind::Rename,
                0,
                tool(),
                &[file(from), Target::new_name(b"/private/tmp", b"moved")],
            )
            .decision
        };
        assert_eq!(rename("/Users/example/Projects"), Decision::Deny);
        assert_eq!(rename("/Users/example"), Decision::Deny);
        assert_eq!(rename("/Users/example/Proj"), Decision::Allow);
        assert_eq!(rename("/Users/example/Projects/Other"), Decision::Allow);
        // Unlinking a parent is not a rename (and fails on a non-empty
        // directory anyway).
        assert_eq!(
            eval(
                &rules,
                EventKind::Unlink,
                0,
                tool(),
                &[file("/Users/example/Projects")]
            )
            .decision,
            Decision::Allow
        );
        let write_only = compile(vec![rule(
            "r1",
            "/Users/example/Projects/Keep",
            Scope::Subtree,
            &[Operation::Write],
        )]);
        assert_eq!(
            eval(
                &write_only,
                EventKind::Rename,
                0,
                tool(),
                &[
                    file("/Users/example/Projects"),
                    Target::new_name(b"/private/tmp", b"m")
                ]
            )
            .decision,
            Decision::Allow
        );
    }

    #[test]
    fn allowed_processes_need_a_valid_signature_except_by_path() {
        let mut protected = rule(
            "r1",
            "/Users/example/Books",
            Scope::Subtree,
            &[Operation::Write],
        );
        protected.allowed = vec![
            "team:ABCDE12345".parse().unwrap(),
            "signing:platform:com.apple.cp".parse().unwrap(),
            "path:/opt/example/bin/sync".parse().unwrap(),
            "cdhash:00112233445566778899aabbccddeeff00112233"
                .parse()
                .unwrap(),
        ];
        let rules = compile(vec![protected]);
        let target = [file("/Users/example/Books/ledger.db")];
        let write =
            |process: Process| eval(&rules, EventKind::Open, FWRITE, process, &target).decision;

        assert_eq!(write(tool()), Decision::Allow);
        let mut invalid = tool();
        invalid.codesigning_flags = CS_SIGNED;
        assert_eq!(write(invalid), Decision::Deny);
        let mut debugged = tool();
        debugged.codesigning_flags |= CS_DEBUGGED;
        assert_eq!(write(debugged), Decision::Deny);
        let mut other_team = tool();
        other_team.team_id = b"ZZZZZ99999";
        assert_eq!(write(other_team), Decision::Deny);

        let mut cp = shell_rm();
        cp.signing_id = b"com.apple.cp";
        cp.executable = b"/bin/cp";
        assert_eq!(write(cp), Decision::Allow);
        assert_eq!(write(shell_rm()), Decision::Deny);
        // A third-party binary claiming Apple's identifier is not Apple's.
        let mut fake = cp;
        fake.platform_binary = false;
        assert_eq!(write(fake), Decision::Deny);

        let mut by_path = shell_rm();
        by_path.executable = b"/opt/example/bin/sync";
        by_path.codesigning_flags = 0;
        by_path.platform_binary = false;
        assert_eq!(write(by_path), Decision::Allow);

        let hash = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff, 0x00, 0x11, 0x22, 0x33,
        ];
        let mut adhoc = shell_rm();
        adhoc.platform_binary = false;
        adhoc.executable = b"/Users/example/bin/tool";
        adhoc.cdhash = Some(&hash);
        assert_eq!(write(adhoc), Decision::Allow);
        adhoc.codesigning_flags = 0;
        assert_eq!(write(adhoc), Decision::Deny);
    }

    #[test]
    fn signing_identifiers_bind_to_their_team() {
        let mut protected = rule(
            "r1",
            "/Users/example/Books",
            Scope::Subtree,
            &[Operation::Delete],
        );
        protected.allowed = vec!["signing:ABCDE12345:com.example.tool".parse().unwrap()];
        let rules = compile(vec![protected]);
        let target = [file("/Users/example/Books/a")];
        assert_eq!(
            eval(&rules, EventKind::Unlink, 0, tool(), &target).decision,
            Decision::Allow
        );
        let mut other = tool();
        other.signing_id = b"com.example.other";
        assert_eq!(
            eval(&rules, EventKind::Unlink, 0, other, &target).decision,
            Decision::Deny
        );
    }

    #[test]
    fn platform_binaries_pass_only_where_a_rule_allows_them() {
        let mut protected = rule(
            "r1",
            "/Users/example/Books",
            Scope::Subtree,
            &[Operation::Delete],
        );
        protected.allow_platform_binaries = true;
        let rules = compile(vec![protected]);
        let target = [file("/Users/example/Books/a")];
        assert_eq!(
            eval(&rules, EventKind::Unlink, 0, shell_rm(), &target).decision,
            Decision::Allow
        );
        assert_eq!(
            eval(&rules, EventKind::Unlink, 0, tool(), &target).decision,
            Decision::Deny
        );
        let mut unsigned = shell_rm();
        unsigned.codesigning_flags = 0;
        assert_eq!(
            eval(&rules, EventKind::Unlink, 0, unsigned, &target).decision,
            Decision::Deny
        );
    }

    #[test]
    fn the_strictest_rule_wins_and_audit_only_records() {
        let mut audit = rule(
            "audit",
            "/Users/example/Shared",
            Scope::Subtree,
            &[Operation::Delete],
        );
        audit.mode = Mode::Audit;
        let mut block = rule(
            "block",
            "/Users/example/Shared/Final",
            Scope::Subtree,
            &[Operation::Delete],
        );
        block.allowed = vec!["team:ABCDE12345".parse().unwrap()];
        let rules = compile(vec![audit, block]);
        let draft = eval(
            &rules,
            EventKind::Unlink,
            0,
            shell_rm(),
            &[file("/Users/example/Shared/draft")],
        );
        assert_eq!(draft.decision, Decision::Audit);
        assert_eq!(draft.authorized_flags, u32::MAX);
        assert!(!draft.cache);
        let last = eval(
            &rules,
            EventKind::Unlink,
            0,
            shell_rm(),
            &[file("/Users/example/Shared/Final/v1")],
        );
        assert_eq!(last.decision, Decision::Deny);
        assert_eq!(rules.rule_id(last.rule.unwrap()), "block");
        // Allowed by the block rule, still recorded by the audit rule.
        let allowed = eval(
            &rules,
            EventKind::Unlink,
            0,
            tool(),
            &[file("/Users/example/Shared/Final/v1")],
        );
        assert_eq!(allowed.decision, Decision::Audit);
        assert_eq!(rules.rule_id(allowed.rule.unwrap()), "audit");
    }

    #[test]
    fn the_extensions_storage_is_reserved_from_every_process() {
        let rules = Compiled::new(
            &RuleSet::default(),
            &["/Library/Application Support/Muster/FileGuard"],
        );
        let target = [file(
            "/Library/Application Support/Muster/FileGuard/rules.json",
        )];
        let verdict = eval(&rules, EventKind::Unlink, 0, shell_rm(), &target);
        assert_eq!(verdict.decision, Decision::Deny);
        assert!(rules.rule_id(verdict.rule.unwrap()).starts_with("builtin:"));
        assert_eq!(
            eval(&rules, EventKind::Open, FREAD, shell_rm(), &target).decision,
            Decision::Allow
        );
        assert_eq!(
            eval(&rules, EventKind::Open, FWRITE, tool(), &target).decision,
            Decision::Deny
        );
    }

    #[test]
    fn new_names_are_joined_without_a_double_slash() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Inbox",
            Scope::Exact,
            &[Operation::Create],
        )]);
        for (dir, name) in [
            (&b"/Users/example"[..], &b"Inbox"[..]),
            (b"/Users/example/", b"inbox"),
        ] {
            let target = [Target::new_name(dir, name)];
            assert_eq!(
                eval(&rules, EventKind::Create, 0, tool(), &target).decision,
                Decision::Deny
            );
        }
        let target = [Target::new_name(b"/Users/example", b"Inboxes")];
        assert_eq!(
            eval(&rules, EventKind::Create, 0, tool(), &target).decision,
            Decision::Allow
        );
    }

    #[test]
    fn truncated_paths_only_match_subtrees_they_already_reach() {
        let rules = compile(vec![
            rule(
                "tree",
                "/Users/example/Deep",
                Scope::Subtree,
                &[Operation::Delete],
            ),
            rule(
                "file",
                "/Users/example/Other/x",
                Scope::Exact,
                &[Operation::Delete],
            ),
        ]);
        let cut = |path: &'static str| {
            let target = [Target {
                truncated: true,
                ..file(path)
            }];
            eval(&rules, EventKind::Unlink, 0, tool(), &target).decision
        };
        assert_eq!(cut("/Users/example/Deep/a/b"), Decision::Deny);
        assert_eq!(cut("/Users/example/Deep"), Decision::Deny);
        assert_eq!(cut("/Users/example/Other/x"), Decision::Allow);
        assert_eq!(cut("/Users/example"), Decision::Allow);
    }

    #[test]
    fn watched_targets_cover_rules_and_the_directories_above_them() {
        let rules = compile(vec![
            rule(
                "tree",
                "/Users/example/Deep",
                Scope::Subtree,
                &[Operation::Delete],
            ),
            rule(
                "file",
                "/Users/example/Notes/today.md",
                Scope::Exact,
                &[Operation::Write],
            ),
        ]);
        let targets: Vec<String> = rules
            .targets()
            .iter()
            .map(|t| format!("{:?} {}", t.kind, t.path))
            .collect();
        assert_eq!(
            targets,
            [
                "RenameLiteral /Users",
                "RenameLiteral /Users/example",
                "Prefix /Users/example/Deep",
                "RenameLiteral /Users/example/Notes",
                "Prefix /Users/example/Notes/",
            ]
        );
        assert_eq!(rules.revision(), 3);
    }

    #[test]
    fn unknown_raw_event_kinds_are_refused() {
        for kind in EventKind::ALL {
            assert_eq!(EventKind::from_raw(kind as u32), Some(kind));
        }
        assert_eq!(EventKind::from_raw(0), None);
        assert_eq!(EventKind::from_raw(17), None);
    }
}
