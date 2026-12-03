//! The compiled rule set and the decision the extension asks for every
//! Endpoint Security authorization event it receives.
//!
//! [`Compiled::evaluate`] runs inside the kernel's deadline: it takes no
//! lock, does no I/O and allocates nothing (unless a name has a character
//! followed by more than three combining marks). Matching is by path
//! component, with names compared as APFS compares them on the default
//! case-insensitive volume (`names`): canonically decomposed and fully case
//! folded. The kernel's own selection of events is byte for byte, so the
//! watch list spells the start of every rule's name in every equivalent way
//! (`watch_prefixes`) and the directories above a rule are kept from moving.
//! Mounts and chroots are judged by where they land: no volume may be
//! mounted over a rule's path, inside it or above it, and no process may
//! take one of those as its root, from which the kernel would name the
//! mount points it mounts (`f_mntonname`) where no rule matches them;
//! Endpoint Security documents file paths as absolute. A mount that shows a rule's
//! files elsewhere (a snapshot of the startup disk, a nullfs view) counts
//! as reading them. When an exempt process mounts one anyway, or the system
//! lists one the extension never heard of, the extension follows it as a
//! [`View`] while the system lists its mount: paths below its mount point
//! are judged as the paths it shows, and the watch list takes them in
//! ([`Compiled::view_of`], [`Compiled::with_views`]).

use serde::{Deserialize, Serialize};

use crate::names::{self, Name};
use crate::rules::{Allowed, Mode, Operation, RuleSet, Scope, SigningTeam};

/// Darwin's open file flags as the kernel reports them (`fflag`).
pub const FREAD: i32 = 0x1;
pub const FWRITE: i32 = 0x2;
/// Kept in `fflag`. The kernel truncates on open whenever it is set, with
/// or without FWRITE, and raises no AUTH_TRUNCATE for it.
pub const O_TRUNC: i32 = 0x400;
/// A process's code-signing flags (`<kern/cs_blobs.h>`). A signing
/// identity counts only while the signature is valid, the process is
/// signed and no debugger has changed its code. Outside Apple's platform it
/// also needs the hardened runtime with library validation in force, so no
/// other team's library runs under it, and neither `get-task-allow` nor an
/// invalid-page allowance, so no other process may drive it through its
/// task port (see `signature_trusted`).
pub const CS_VALID: u32 = 0x0000_0001;
pub const CS_GET_TASK_ALLOW: u32 = 0x0000_0004;
pub const CS_FORCED_LV: u32 = 0x0000_0010;
pub const CS_INVALID_ALLOWED: u32 = 0x0000_0020;
pub const CS_HARD: u32 = 0x0000_0100;
pub const CS_KILL: u32 = 0x0000_0200;
pub const CS_REQUIRE_LV: u32 = 0x0000_2000;
pub const CS_RUNTIME: u32 = 0x0001_0000;
pub const CS_DEBUGGED: u32 = 0x1000_0000;
pub const CS_SIGNED: u32 = 0x2000_0000;

/// setattrlist(2)'s settable common attributes (`<sys/attr.h>`), which the
/// extension passes as an event's detail.
const ATTR_CMN_SCRIPT: u32 = 0x0000_0100;
const ATTR_CMN_CRTIME: u32 = 0x0000_0200;
const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
const ATTR_CMN_CHGTIME: u32 = 0x0000_0800;
const ATTR_CMN_ACCTIME: u32 = 0x0000_1000;
const ATTR_CMN_BKUPTIME: u32 = 0x0000_2000;
const ATTR_CMN_FNDRINFO: u32 = 0x0000_4000;
const ATTR_CMN_OWNERID: u32 = 0x0000_8000;
const ATTR_CMN_GRPID: u32 = 0x0001_0000;
const ATTR_CMN_ACCESSMASK: u32 = 0x0002_0000;
const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
const ATTR_CMN_EXTENDED_SECURITY: u32 = 0x0040_0000;
const ATTR_CMN_UUID: u32 = 0x0080_0000;
const ATTR_CMN_GRPUUID: u32 = 0x0100_0000;
const ATTR_CMN_ADDEDTIME: u32 = 0x1000_0000;
const ATTR_CMN_DATA_PROTECT_FLAGS: u32 = 0x4000_0000;

/// How many leading base characters of a rule's name the watch list spells
/// in every equivalent way, and the most spellings one rule may take; a
/// name that needs more is spelled over fewer characters.
const SPELLED: usize = 3;
const MAX_SPELLINGS: usize = 64;

/// What an open can do to a file. A rule watching any of them sees every
/// open of its files, because the kernel caches an open's answer for the
/// file and not for the flags asked.
const OPENS: u16 = Operation::Read.bit() | Operation::Write.bit() | Operation::Truncate.bit();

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
    /// Mounting a file system: its mount point, and what it mounts
    /// ([`Role::Mounted`]).
    Mount = 17,
    /// Changing a process's root directory; the target is the new root.
    Chroot = 18,
}

impl EventKind {
    pub const ALL: [EventKind; 18] = [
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
        EventKind::Mount,
        EventKind::Chroot,
    ];

    pub fn from_raw(raw: u32) -> Option<EventKind> {
        EventKind::ALL.into_iter().find(|kind| *kind as u32 == raw)
    }
}

/// `detail` of a mount: what its `statfs` says about the file system.
/// Mounted read-only (`MNT_RDONLY`).
pub const MOUNT_READ_ONLY: i32 = 0x1;
/// A nullfs mount: what it mounts is a directory, shown again at
/// `d/<its name>` below the mount point.
pub const MOUNT_NULLFS: i32 = 0x2;
/// An APFS mount (`f_fstypename`), whose `name@device` is a snapshot.
pub const MOUNT_APFS: i32 = 0x4;

/// The most snapshots of the startup disk the engine follows at once (see
/// [`View`]). Only a process every rule that protects reading exempts can
/// mount one, so these slots are kept apart from nullfs views, which any
/// process can have Launch Services make by opening a quarantined app.
pub const MAX_SNAPSHOT_VIEWS: usize = 32;
/// The most nullfs views the engine follows at once.
pub const MAX_NULLFS_VIEWS: usize = 32;
/// The most views of both kinds.
pub const MAX_VIEWS: usize = MAX_SNAPSHOT_VIEWS + MAX_NULLFS_VIEWS;
/// How many views inside views a path is followed through.
const MAX_NESTED: usize = 4;

/// A mounted view of the rules' files, allowed because the process that
/// mounted it was exempt: a snapshot of the startup disk's Data volume, or
/// a nullfs view of a directory a rule relates to. While it stays mounted,
/// a path below its mount point is judged as the path it shows, by the same
/// rules and exceptions, and watched (see [`Compiled::with_views`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// Where it is mounted (`f_mntonname`).
    pub mount_point: Box<[u8]>,
    /// The directory it shows: `/` for a snapshot of the Data volume, whose
    /// root holds what the firmlinked paths name, at the mount point; the
    /// mounted directory for nullfs, at `d/<its name>` below the mount
    /// point.
    pub source: Box<[u8]>,
    /// A snapshot of the startup disk: it shows only rules on that disk.
    pub snapshot: bool,
    /// Mounted read-only, as a snapshot always is: through it only rules
    /// that protect reading have anything to protect.
    pub read_only: bool,
}

/// What a mount shows of the rules' files (see [`Compiled::view_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The view to follow, or None when its mount point or source is not
    /// an absolute path the engine can follow.
    pub view: Option<View>,
    /// The first block rule that would refuse the mount to a process it
    /// does not exempt, and the operation: what refuses it when the view
    /// cannot be followed.
    pub blocks: Option<(usize, Operation)>,
}

/// Which file of an event a target is: the one acted on, or where the
/// result goes (rename, link, clone and copy destinations, a created file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Source,
    Destination,
    /// What a mount makes visible at its mount point (`f_mntfromname`): a
    /// device, a snapshot (`name@/dev/diskNsM`), a share or a directory.
    Mounted,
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
    /// `fflag` of an open; the requested common attributes
    /// (`attrlist.commonattr`) of a setattrlist, or every bit set when it
    /// also names other attribute groups; `MOUNT_*` bits of a mount;
    /// ignored otherwise.
    pub detail: i32,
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
    /// Only renames, unlinks, clones, copies and chroots of exactly this
    /// path: a directory above a protected path (or above the Data volume's
    /// mount point), or a followed view's mount point or a directory above
    /// it. Moving or removing it would move the protected path out of its
    /// rule (the view out of the watch list) or let the directory come back
    /// in another spelling; cloning it copies the protected path; making it
    /// a process's root would let that process name the path otherwise.
    /// (Mounts are not selected by path: the kernel delivers every one.)
    AncestorLiteral,
}

#[derive(Clone, Debug)]
struct CompiledRule {
    id: String,
    path: Box<[u8]>,
    /// The path's components, compared as APFS compares names.
    components: Box<[Name]>,
    /// What the kernel reports for this rule (`watch_prefixes`).
    watch: Box<[Box<[u8]>]>,
    subtree: bool,
    ops: u16,
    block: bool,
    allowed: Box<[Allowed]>,
    allow_platform: bool,
    /// Not under `/Volumes`: on the startup disk, whose snapshots show it.
    startup: bool,
}

impl CompiledRule {
    fn new(
        id: String,
        path: &str,
        subtree: bool,
        ops: u16,
        block: bool,
        allowed: Box<[Allowed]>,
        allow_platform: bool,
    ) -> CompiledRule {
        CompiledRule {
            id,
            path: path.as_bytes().into(),
            components: path
                .split('/')
                .filter(|c| !c.is_empty())
                .map(Name::new)
                .collect(),
            watch: watch_prefixes(path)
                .into_iter()
                .map(|prefix| prefix.into_bytes().into_boxed_slice())
                .collect(),
            subtree,
            ops,
            block,
            allowed,
            allow_platform,
            startup: !names::within(path, "/Volumes"),
        }
    }
}

/// The kernel watch prefixes of a rule path: its directory plus every way
/// the first base characters of its name can be spelled by a name APFS
/// treats as the same (`names::spellings`). Endpoint Security selects
/// paths byte for byte while [`Compiled::evaluate`] compares names as APFS
/// does, so the exact bytes would miss the path made or renamed in another
/// spelling, and the whole directory would put every sibling on the
/// extension's synchronous path. The path and everything below it, in any
/// spelling, start with one of these; the directories above it stay put
/// because `evaluate` refuses to move or remove them. A name that begins
/// with a combining mark is watched through its whole directory.
pub(crate) fn watch_prefixes(path: &str) -> Vec<String> {
    let (dir, name) = match path.rfind('/') {
        Some(at) => (&path[..at], &path[at + 1..]),
        None => ("", path),
    };
    match (1..=SPELLED)
        .rev()
        .find_map(|starters| names::spellings(name, starters, MAX_SPELLINGS))
    {
        Some(spellings) => spellings
            .into_iter()
            .map(|start| format!("{dir}/{start}"))
            .collect(),
        None => vec![format!("{dir}/")],
    }
}

/// A validated rule set ready for the hot path.
#[derive(Clone, Debug, Default)]
pub struct Compiled {
    rules: Vec<CompiledRule>,
    revision: u64,
    /// What the rules alone need watched.
    rule_targets: Vec<MuteTarget>,
    /// With the views' paths.
    targets: Vec<MuteTarget>,
    /// The devices of the startup disk's Data volume (`/dev/diskNsM`), whose
    /// snapshots show every rule's files.
    startup_volumes: Vec<Box<[u8]>>,
    views: Vec<CompiledView>,
}

/// A [`View`] ready for the hot path.
#[derive(Clone, Debug)]
struct CompiledView {
    view: View,
    /// The mount point as the kernel may name paths below it: as reported,
    /// and through the Data volume's mount point (or without it).
    points: Vec<Box<[u8]>>,
    /// What it shows, as the rules name it: firmlinked, `/` for the Data
    /// volume's root.
    source: Box<[u8]>,
    /// `source` through the views it is inside, if any.
    shows: Box<[u8]>,
    /// For nullfs, the name the source has below `d`: its last component.
    name: Box<[u8]>,
}

/// What a path at or below a followed view's mount point is.
enum Through<'a> {
    /// The path the view shows there.
    Path(Vec<u8>),
    /// A directory of the view above what it shows: a nullfs view's mount
    /// point and its `d`.
    Above(&'a CompiledView),
}

impl CompiledView {
    /// None for a mount point or source that is not an absolute path, a
    /// mount point that is `/`, or a nullfs view of `/`.
    fn new(view: &View) -> Option<CompiledView> {
        let point = without_trailing_slashes(&view.mount_point);
        let source = without_trailing_slashes(&view.source);
        if !absolute(point) || point == b"/" || !absolute(source) {
            return None;
        }
        let name: Box<[u8]> = source
            .rsplit(|b| *b == b'/')
            .next()
            .unwrap_or_default()
            .into();
        if !view.snapshot && name.is_empty() {
            return None;
        }
        let mut points: Vec<Box<[u8]>> = vec![point.into()];
        match data_volume_alias(&Target::file(point, Role::Source)) {
            Some(Alias::Path(other)) => points.push(other.path.into()),
            Some(Alias::AboveAll) => {}
            None if !first_component(point).eq_ignore_ascii_case(b"System") => {
                points.push([b"/System/Volumes/Data", point].concat().into());
            }
            None => {}
        }
        let source: Box<[u8]> = match data_volume_alias(&Target::file(source, Role::Source)) {
            Some(Alias::Path(other)) => other.path.into(),
            Some(Alias::AboveAll)
                if Joined::new(&Target::file(source, Role::Source))
                    .components()
                    .count()
                    == DATA_VOLUME.len() =>
            {
                b"/".as_slice().into()
            }
            _ => source.into(),
        };
        Some(CompiledView {
            view: view.clone(),
            points,
            shows: source.clone(),
            source,
            name,
        })
    }

    /// What the view shows at `rest` (empty, or starting with `/`) below
    /// its mount point. A snapshot shows the Data volume's root there. A
    /// nullfs mount shows a directory holding only `d` (also found as `D`
    /// on a case-insensitive volume), which holds only the source under its
    /// own name (xnu's `nullfs_special_lookup`); the names are compared as
    /// APFS compares them, because the kernel spells a name below nullfs
    /// as the lookup that found it did. None for a name that does not
    /// exist there.
    fn show(&self, rest: &[u8]) -> Option<Through<'_>> {
        if self.view.snapshot {
            return Some(Through::Path(shown_at(&self.source, rest.to_vec())));
        }
        let (first, after) = split_component(rest);
        if first.is_empty() {
            return Some(Through::Above(self));
        }
        if !same_component(first, b"d") {
            return None;
        }
        let (second, more) = split_component(after);
        if second.is_empty() {
            return Some(Through::Above(self));
        }
        if !same_component(second, &self.name) {
            return None;
        }
        Some(Through::Path(shown_at(&self.source, more.to_vec())))
    }
}

/// The first component of `path` (after any slashes) and what follows it
/// (empty, or starting with `/`).
fn split_component(path: &[u8]) -> (&[u8], &[u8]) {
    let start = path.iter().position(|b| *b != b'/').unwrap_or(path.len());
    let path = &path[start..];
    let end = path.iter().position(|b| *b == b'/').unwrap_or(path.len());
    path.split_at(end)
}

/// Two names, compared as APFS compares them.
fn same_component(a: &[u8], b: &[u8]) -> bool {
    a == b
        || match (std::str::from_utf8(a), std::str::from_utf8(b)) {
            (Ok(a), Ok(b)) => names::same_name(a, b),
            _ => false,
        }
}

/// How a name an event is judged by relates to the target (see
/// `Compiled::each_name`).
#[derive(Clone, Copy, Debug)]
enum Seen {
    /// The name is the target, or the target under another name.
    Itself,
    /// The target is above every path on the Data volume, which holds
    /// every rule's path.
    AboveAll,
    /// The target is above this name, which a view shows elsewhere: above
    /// every rule the name relates to that the view shows
    /// ([`CompiledRule::shown_through`]).
    Above { snapshot: bool, read_only: bool },
}

impl Seen {
    fn relation(
        self,
        rule: &CompiledRule,
        path: &Joined,
        truncated: bool,
        kind: EventKind,
    ) -> Relation {
        match self {
            Seen::AboveAll => Relation::Ancestor,
            Seen::Above {
                snapshot,
                read_only,
            } => {
                if !rule.shown_through(snapshot, read_only) {
                    Relation::None
                } else if path.is_root() || rule.relation(path, false) != Relation::None {
                    Relation::Ancestor
                } else {
                    Relation::None
                }
            }
            Seen::Itself => match rule.relation(path, truncated) {
                // The root directory is above every rule. Mounting over it
                // (or showing it elsewhere) concerns them all; making it the
                // root changes nothing.
                Relation::None if kind == EventKind::Mount && path.is_root() => Relation::Ancestor,
                relation => relation,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relation {
    None,
    /// The target is the rule's path.
    Root,
    /// The target is below the path of a subtree rule.
    Below,
    /// The target is a directory above the rule's path.
    Ancestor,
}

impl Relation {
    fn covered(self) -> bool {
        matches!(self, Relation::Root | Relation::Below)
    }
}

/// Where the Data volume's firmlinked paths (`/Users`, `/Library`, ...)
/// also appear; the kernel may name a mount point either way.
const DATA_VOLUME: [&str; 3] = ["System", "Volumes", "Data"];

impl Compiled {
    /// `set` must come from [`RuleSet::parse`] or [`RuleSet::normalize`].
    /// `reserved` are directories no process may change whatever the rules
    /// say: the extension's own storage (it is itself muted, so its own
    /// writes are never seen).
    pub fn new(set: &RuleSet, reserved: &[&str]) -> Compiled {
        let mut rules: Vec<CompiledRule> = set
            .rules
            .iter()
            .map(|rule| {
                CompiledRule::new(
                    rule.id.clone(),
                    &rule.path,
                    rule.scope == Scope::Subtree,
                    rule.operation_bits(),
                    rule.mode == Mode::Block,
                    rule.allowed.clone().into_boxed_slice(),
                    rule.allow_platform_binaries,
                )
            })
            .collect();
        let changes = Operation::ALL
            .into_iter()
            .filter(|op| *op != Operation::Read)
            .fold(0, |bits, op| bits | op.bit());
        for path in reserved {
            rules.push(CompiledRule::new(
                format!("builtin:{path}"),
                path,
                true,
                changes,
                true,
                Box::new([]),
                false,
            ));
        }
        let mut targets = Vec::new();
        for rule in &rules {
            for prefix in &rule.watch {
                targets.push(MuteTarget {
                    path: String::from_utf8_lossy(prefix).into_owned(),
                    kind: MuteKind::Prefix,
                });
            }
            let path = String::from_utf8_lossy(&rule.path).into_owned();
            for (at, _) in path.match_indices('/').skip(1) {
                targets.push(MuteTarget {
                    path: path[..at].to_string(),
                    kind: MuteKind::AncestorLiteral,
                });
            }
        }
        // The Data volume's mount point and the directories above it hold
        // every rule's path too (`data_volume_alias`), for a chroot.
        if !rules.is_empty() {
            for depth in 1..=DATA_VOLUME.len() {
                targets.push(MuteTarget {
                    path: format!("/{}", DATA_VOLUME[..depth].join("/")),
                    kind: MuteKind::AncestorLiteral,
                });
            }
        }
        targets.sort();
        targets.dedup();
        Compiled {
            rules,
            revision: set.revision,
            rule_targets: targets.clone(),
            targets,
            startup_volumes: Vec::new(),
            views: Vec::new(),
        }
    }

    /// Tells the rules which devices hold the startup disk's Data volume
    /// (its `statfs` `f_mntfromname`, such as `/dev/disk3s5`), so that
    /// mounting a snapshot of it counts as reading every rule's files. Only
    /// canonical device names (`/dev/diskN…`) are kept.
    pub fn with_startup_volumes<I, D>(mut self, devices: I) -> Compiled
    where
        I: IntoIterator<Item = D>,
        D: AsRef<[u8]>,
    {
        self.startup_volumes = devices
            .into_iter()
            .filter_map(|device| canonical_device(device.as_ref()).map(Box::from))
            .collect();
        self
    }

    /// These rules following `views` (at most [`MAX_SNAPSHOT_VIEWS`]
    /// snapshots and [`MAX_NULLFS_VIEWS`] nullfs views, the first ones;
    /// one the engine cannot follow is dropped): a path below a view's
    /// mount point is also judged as the path it shows, and the watch list
    /// takes in the view's mount point, the directories above it and,
    /// below it, what the rules need watched where the view shows them.
    pub fn with_views(&self, views: &[View]) -> Compiled {
        let (mut snapshots, mut nullfs) = (0, 0);
        let mut compiled = Compiled {
            rules: self.rules.clone(),
            revision: self.revision,
            rule_targets: self.rule_targets.clone(),
            targets: Vec::new(),
            startup_volumes: self.startup_volumes.clone(),
            views: views
                .iter()
                .filter_map(CompiledView::new)
                .filter(|view| {
                    let (count, most) = if view.view.snapshot {
                        (&mut snapshots, MAX_SNAPSHOT_VIEWS)
                    } else {
                        (&mut nullfs, MAX_NULLFS_VIEWS)
                    };
                    *count += 1;
                    *count <= most
                })
                .collect(),
        };
        // A view of a directory another view shows shows the files there.
        let shows: Vec<Option<Vec<u8>>> = compiled
            .views
            .iter()
            .map(
                |view| match compiled.shown_path(&Target::file(&view.source, Role::Source)) {
                    Some(Through::Path(path)) => Some(path),
                    _ => None,
                },
            )
            .collect();
        for (view, shows) in compiled.views.iter_mut().zip(shows) {
            if let Some(shows) = shows {
                view.shows = shows.into();
            }
        }
        let mut targets = self.rule_targets.clone();
        for view in &compiled.views {
            targets.extend(view_targets(&compiled.rules, view));
        }
        targets.sort();
        targets.dedup();
        compiled.targets = targets;
        compiled
    }

    /// The views these rules follow.
    pub fn views(&self) -> impl Iterator<Item = &View> {
        self.views.iter().map(|view| &view.view)
    }

    /// What the followed view mounted at `point` adds to the watch list;
    /// empty when no view is followed there.
    pub fn view_targets(&self, point: &[u8]) -> Vec<MuteTarget> {
        let point = without_trailing_slashes(point);
        self.views
            .iter()
            .filter(|view| without_trailing_slashes(&view.view.mount_point) == point)
            .flat_map(|view| view_targets(&self.rules, view))
            .collect()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn targets(&self) -> &[MuteTarget] {
        &self.targets
    }

    /// What an allowed mount would show of the rules' files, to follow as
    /// a [`View`] while it stays mounted: a snapshot of the startup disk's
    /// Data volume, or a nullfs view of a directory a rule relates to,
    /// whenever a rule watches what it shows. None for any other mount.
    /// Exceptions are not consulted: whoever mounted it, every other
    /// process reads through it.
    pub fn view_of(&self, event: &Event) -> Option<Shown> {
        if event.kind != EventKind::Mount {
            return None;
        }
        let point = event.targets.iter().find(|t| t.role == Role::Source)?;
        let mounted = event.targets.iter().find(|t| t.role == Role::Mounted)?;
        let snapshot = self.shows_startup(event, mounted);
        if !snapshot && event.detail & MOUNT_NULLFS == 0 {
            return None;
        }
        let mut watched_any = false;
        let mut blocks = None;
        self.each_name(event, mounted, &mut |name, seen| {
            let path = Joined::new(name);
            for (index, rule) in self.rules.iter().enumerate() {
                let relation = seen.relation(rule, &path, name.truncated, event.kind);
                let Some((watched, performed, named)) = rule.shown(event, relation, snapshot)
                else {
                    continue;
                };
                if watched == 0 {
                    continue;
                }
                watched_any = true;
                if rule.block && blocks.is_none() && watched & performed != 0 {
                    blocks = Some((index, named.unwrap_or(Operation::Read)));
                }
            }
        });
        if !watched_any {
            return None;
        }
        let view = View {
            mount_point: point.path.into(),
            source: if snapshot {
                b"/".as_slice().into()
            } else {
                mounted.path.into()
            },
            snapshot,
            read_only: snapshot || event.detail & MOUNT_READ_ONLY != 0,
        };
        let followed = !point.truncated && !mounted.truncated && CompiledView::new(&view).is_some();
        Some(Shown {
            view: followed.then_some(view),
            blocks,
        })
    }

    pub fn rule_id(&self, index: usize) -> &str {
        self.rules.get(index).map(|r| r.id.as_str()).unwrap_or("")
    }

    /// The one decision: the strictest objection of any rule to any target
    /// of the event. A rule objects when it covers the target, covers one of
    /// the operations the event performs on that target, and the process is
    /// not one it allows. A rename or hard link that gives a covered file a
    /// name outside the rule; a rename onto a covered file or an exchange
    /// with one; moving, removing or cloning a directory above the rule's
    /// path; mounting over the path, inside it or above it; and making one
    /// of those a process's root, count as the operations they would let
    /// escape (see `CompiledRule::watches`). No exception lets a process
    /// mount there or move its root there. Mounting a view of the rule's
    /// files elsewhere (a snapshot of the startup disk, a nullfs view)
    /// counts as reading them, or as everything when the view is writable.
    /// A path below a view the engine follows is judged as the path it
    /// shows too, and a directory above its mount point as above that.
    /// Block beats audit beats allow.
    pub fn evaluate(&self, event: &Event) -> Verdict {
        let trusted = signature_trusted(&event.process);
        let mut verdict = Verdict {
            cache: true,
            ..Verdict::FAIL_OPEN
        };
        let mut process_mattered = false;
        for (target_index, target) in event.targets.iter().enumerate() {
            let performed = operations_for(event.kind, target, event.detail);
            let snapshot = self.shows_startup(event, target);
            self.each_name(event, target, &mut |name, seen| {
                let path = Joined::new(name);
                for (rule_index, rule) in self.rules.iter().enumerate() {
                    let relation = seen.relation(rule, &path, name.truncated, event.kind);
                    let Some((watched, performed, named)) =
                        rule.watches(event, name, relation, performed, snapshot)
                    else {
                        continue;
                    };
                    if watched == 0 {
                        continue;
                    }
                    process_mattered = true;
                    let objected = watched & performed;
                    // The process that mounts is usually a system helper
                    // acting for whoever asked, so no exception covers what
                    // a mount or a new root does to the path. Reading
                    // through what a mount shows is like reading the files.
                    let excepted = match event.kind {
                        EventKind::Chroot => false,
                        EventKind::Mount => {
                            target.role == Role::Mounted && rule.allows(&event.process, trusted)
                        }
                        _ => rule.allows(&event.process, trusted),
                    };
                    if objected == 0 || excepted {
                        continue;
                    }
                    let decision = if rule.block {
                        Decision::Deny
                    } else {
                        Decision::Audit
                    };
                    if rank(decision) > rank(verdict.decision) {
                        verdict.decision = decision;
                        verdict.operation = Some(named.unwrap_or_else(|| reported(objected)));
                        verdict.rule = Some(rule_index);
                        verdict.target = target_index;
                    }
                }
            });
        }
        verdict.cache = verdict.decision == Decision::Allow && !process_mattered;
        if verdict.decision == Decision::Deny {
            verdict.authorized_flags = 0;
        }
        verdict
    }

    /// Calls `judge` with every name the rules judge a target by: the
    /// target itself; for a mount point, a mounted directory or a new root,
    /// its name through the Data volume's mount point; below a followed
    /// view, the path the view shows; at or above a view's mount point (or
    /// its `d`), what the view shows. Allocates only for a path below a
    /// view.
    fn each_name(&self, event: &Event, target: &Target, judge: &mut dyn FnMut(&Target, Seen)) {
        let places = matches!(event.kind, EventKind::Mount | EventKind::Chroot);
        // A nullfs source the engine cannot place could be anything.
        if event.kind == EventKind::Mount
            && target.role == Role::Mounted
            && event.detail & MOUNT_NULLFS != 0
            && !absolute(target.path)
        {
            judge(target, Seen::AboveAll);
            return;
        }
        judge(target, Seen::Itself);
        if places {
            match data_volume_alias(target) {
                Some(Alias::Path(other)) => judge(&other, Seen::Itself),
                Some(Alias::AboveAll) => judge(target, Seen::AboveAll),
                None => {}
            }
        }
        // Mounting over a view, inside it or above it covers the view's
        // names, not the files it shows, whose own paths keep naming them;
        // the view is dropped once the mounts are listed again.
        if self.views.is_empty() || (event.kind == EventKind::Mount && target.role == Role::Source)
        {
            return;
        }
        match self.shown_path(target) {
            Some(Through::Path(shown)) => {
                let name = Target {
                    path: &shown,
                    name: b"",
                    ..*target
                };
                // The root a view shows is not the root: making it one, or
                // mounting over it, concerns every rule it shows.
                if places && Joined::new(&name).is_root() {
                    judge(&name, Seen::AboveAll);
                } else {
                    judge(&name, Seen::Itself);
                }
                match data_volume_alias(&name) {
                    Some(Alias::Path(other)) => judge(&other, Seen::Itself),
                    Some(Alias::AboveAll) if places => judge(&name, Seen::AboveAll),
                    _ => {}
                }
            }
            Some(Through::Above(view)) => judge(
                &Target::file(&view.shows, target.role),
                Seen::Above {
                    snapshot: view.view.snapshot,
                    read_only: view.view.read_only,
                },
            ),
            None => {}
        }
        // Moving a view's mount point, or a directory above it, moves the
        // view out of the watch list.
        let path = Joined::new(target);
        for view in &self.views {
            if view.points.iter().any(|point| path.is_at_or_above(point)) {
                judge(
                    &Target::file(&view.shows, target.role),
                    Seen::Above {
                        snapshot: view.view.snapshot,
                        read_only: view.view.read_only,
                    },
                );
            }
        }
    }

    /// What a target at or below a followed view's mount point is, through
    /// views inside views at most `MAX_NESTED` deep. None for a name the
    /// view does not have.
    fn shown_path(&self, target: &Target) -> Option<Through<'_>> {
        let joined = Joined::new(target);
        let (view, at) = self.view_below(&joined)?;
        let rest: Vec<u8> = joined.bytes().skip(at).collect();
        let mut path = match view.show(&rest)? {
            Through::Path(path) => path,
            above => return Some(above),
        };
        for _ in 1..MAX_NESTED {
            let found = self.view_below(&Joined::new(&Target::file(&path, target.role)));
            let Some((view, at)) = found else {
                break;
            };
            match view.show(&path[at..])? {
                Through::Path(next) => path = next,
                above => return Some(above),
            }
        }
        Some(Through::Path(path))
    }

    /// The innermost followed view a path is at or below, and the length
    /// of the mount point it starts with.
    fn view_below(&self, path: &Joined) -> Option<(&CompiledView, usize)> {
        let mut found: Option<(&CompiledView, usize)> = None;
        for view in &self.views {
            for point in &view.points {
                if path.is_at_or_below(point) && found.is_none_or(|(_, at)| point.len() > at) {
                    found = Some((view, point.len()));
                }
            }
        }
        found
    }

    /// What a mount makes visible is a snapshot of the startup disk's Data
    /// volume: an APFS `name@device`, as APFS names a mounted snapshot. It
    /// fails closed: any such name counts unless its device is spelled
    /// canonically (`/dev/diskN…`, `/dev/rdiskN…`) and is another one, so a
    /// mount that names the startup device another way still counts.
    fn shows_startup(&self, event: &Event, target: &Target) -> bool {
        if event.kind != EventKind::Mount
            || target.role != Role::Mounted
            || event.detail & MOUNT_APFS == 0
        {
            return false;
        }
        let Some(at) = target.path.iter().rposition(|b| *b == b'@') else {
            return false;
        };
        match canonical_device(&target.path[at + 1..]) {
            Some(device) => {
                self.startup_volumes.is_empty()
                    || self.startup_volumes.iter().any(|v| v[..] == *device)
            }
            None => true,
        }
    }
}

/// The device's name (`diskNsM`) when `path` spells it as the kernel does:
/// `/dev/` and the raw device's `r`, `disk`, then numbers without leading
/// zeros separated by `s`.
fn canonical_device(path: &[u8]) -> Option<&[u8]> {
    let name = path.strip_prefix(b"/dev/")?;
    let name = name.strip_prefix(b"r").unwrap_or(name);
    let numbers = name.strip_prefix(b"disk")?;
    numbers
        .split(|b| *b == b's')
        .all(|n| {
            !n.is_empty() && n.iter().all(u8::is_ascii_digit) && (n.len() == 1 || n[0] != b'0')
        })
        .then_some(name)
}

/// What a view shows at `rest` (empty, or starting with `/`) below its
/// mount point.
fn shown_at(source: &[u8], rest: Vec<u8>) -> Vec<u8> {
    match (source, rest.is_empty()) {
        (b"/", true) => b"/".to_vec(),
        (b"/", false) => rest,
        _ => [source, &rest].concat(),
    }
}

/// An absolute path without `.` or `..` components.
fn absolute(path: &[u8]) -> bool {
    path.starts_with(b"/")
        && path
            .split(|b| *b == b'/')
            .all(|component| component != b"." && component != b"..")
}

fn without_trailing_slashes(path: &[u8]) -> &[u8] {
    let end = path.iter().rposition(|b| *b != b'/').map_or(0, |at| at + 1);
    if end == 0 && !path.is_empty() {
        &path[..1]
    } else {
        &path[..end]
    }
}

fn first_component(path: &[u8]) -> &[u8] {
    path.split(|b| *b == b'/')
        .find(|c| !c.is_empty())
        .unwrap_or_default()
}

/// What a followed view needs watched: its mount point and the directories
/// above it as literals and, below it, everything for a nullfs view (the
/// kernel spells names below nullfs as each lookup did, so no prefix of a
/// rule's name would hold), or, for a snapshot, every path at which it
/// shows a rule's watch prefixes and the directories above the rule's
/// path (APFS reports names in their spelling on disk). Nothing when it
/// shows no rule.
fn view_targets(rules: &[CompiledRule], view: &CompiledView) -> Vec<MuteTarget> {
    let source = Target::file(&view.shows, Role::Source);
    let source_path = Joined::new(&source);
    let depth = source_path.components().count();
    let mut prefixes: Vec<Vec<u8>> = Vec::new();
    let mut literals: Vec<Vec<u8>> = Vec::new();
    let mut related = false;
    for rule in rules {
        if !rule.shown_through(view.view.snapshot, view.view.read_only) {
            continue;
        }
        let relation = if source_path.is_root() {
            Relation::Ancestor
        } else {
            rule.relation(&source_path, false)
        };
        match relation {
            Relation::None => {}
            _ if !view.view.snapshot => {
                related = true;
                prefixes = vec![b"/".to_vec()];
            }
            // Everything the view shows is the rule's.
            Relation::Root | Relation::Below => {
                related = true;
                prefixes.push(b"/".to_vec());
            }
            Relation::Ancestor => {
                related = true;
                for prefix in &rule.watch {
                    prefixes.push(below_components(prefix, depth));
                }
                let components: Vec<&[u8]> = rule
                    .path
                    .split(|b| *b == b'/')
                    .filter(|c| !c.is_empty())
                    .collect();
                for end in depth + 1..components.len() {
                    literals.push(
                        components[depth..end]
                            .iter()
                            .flat_map(|c| [b"/".as_slice(), c])
                            .flatten()
                            .copied()
                            .collect(),
                    );
                }
            }
        }
    }
    if !related {
        return Vec::new();
    }
    let target = |path: Vec<u8>, kind| MuteTarget {
        path: String::from_utf8_lossy(&path).into_owned(),
        kind,
    };
    let mut targets = Vec::new();
    for point in &view.points {
        for rest in &prefixes {
            targets.push(target([point, &rest[..]].concat(), MuteKind::Prefix));
        }
        for rest in &literals {
            targets.push(target(
                [point, &rest[..]].concat(),
                MuteKind::AncestorLiteral,
            ));
        }
        for (at, _) in point
            .iter()
            .enumerate()
            .filter(|(at, b)| **b == b'/' && *at > 0)
        {
            targets.push(target(point[..at].to_vec(), MuteKind::AncestorLiteral));
        }
        targets.push(target(point.to_vec(), MuteKind::AncestorLiteral));
    }
    targets
}

/// A watch prefix (`/a/b/c…`) without its first `depth` components, as a
/// path below a view of the directory those components name.
fn below_components(prefix: &[u8], depth: usize) -> Vec<u8> {
    let parts: Vec<&[u8]> = prefix
        .strip_prefix(b"/")
        .unwrap_or(prefix)
        .split(|b| *b == b'/')
        .collect();
    parts
        .get(depth..)
        .unwrap_or_default()
        .iter()
        .flat_map(|part| [b"/".as_slice(), part])
        .flatten()
        .copied()
        .collect()
}

impl CompiledRule {
    /// Whether a view shows this rule: a snapshot only the startup disk's
    /// rules, and a read-only view (a snapshot always is) only rules that
    /// protect reading, since nothing else can be done through it. The
    /// process that mounted it is exempt from every such block rule, or
    /// the mount was refused, so these rules never keep it from cleaning
    /// up after the view.
    fn shown_through(&self, snapshot: bool, read_only: bool) -> bool {
        (!snapshot || self.startup) && (!read_only || self.ops & Operation::Read.bit() != 0)
    }

    /// What this rule makes of one target of an event: the operations it
    /// watches there, those the event performs, and the operation a record
    /// names when it is not simply the first change. None when the target
    /// is no concern of the rule.
    fn watches(
        &self,
        event: &Event,
        target: &Target,
        relation: Relation,
        performed: u16,
        snapshot: bool,
    ) -> Option<(u16, u16, Option<Operation>)> {
        use Operation as O;
        let everything = |named| Some((self.ops, self.ops, Some(named)));
        if event.kind == EventKind::Mount && target.role == Role::Mounted {
            return self.shown(event, relation, snapshot);
        }
        match relation {
            Relation::None => None,
            // What the path names is replaced by another volume's content.
            _ if event.kind == EventKind::Mount => everything(O::Mount),
            // The process could mount over the path unseen from its new
            // root: the kernel names a mount point from the mounting
            // process's root, where no rule matches it.
            _ if event.kind == EventKind::Chroot => everything(O::Chroot),
            // The new name reaches the same file where the rule does not
            // look, so it would expose everything the rule protects.
            _ if relation.covered() && self.escapes(event, target) => {
                everything(if event.kind == EventKind::Link {
                    O::Link
                } else {
                    O::Rename
                })
            }
            // Exchanging data moves a covered file's content to the other
            // file. A rename onto an existing covered file replaces it, and
            // may swap it out (`renamex_np` with RENAME_SWAP has no flag of
            // its own in the event); a rename that only changes the
            // spelling of a covered name reaches the kernel as a rename
            // onto itself, so the new name is not known either.
            _ if relation.covered() && event.kind == EventKind::ExchangeData => {
                everything(O::Exchange)
            }
            _ if relation.covered()
                && event.kind == EventKind::Rename
                && target.role == Role::Destination
                && target.name.is_empty() =>
            {
                everything(O::Rename)
            }
            // An open is cached for the file, so any open this rule watches
            // makes the process matter, not only the one asked for now.
            Relation::Root | Relation::Below if event.kind == EventKind::Open => {
                Some((self.ops & OPENS, performed, None))
            }
            Relation::Root | Relation::Below => Some((self.ops & performed, performed, None)),
            Relation::Ancestor => match event.kind {
                // Moving a directory above the path moves the path out of
                // the rule; removing it (only possible while the path does
                // not exist) lets it come back in another spelling, which
                // the kernel would no longer report.
                EventKind::Rename => Some((self.ops, self.ops, Some(O::Rename))),
                EventKind::Unlink => Some((self.ops, self.ops, Some(O::Delete))),
                // clonefile(2) copies a whole directory in one event.
                EventKind::Clone | EventKind::CopyFile if target.role == Role::Source => {
                    let copies = self.ops & (O::Clone.bit() | O::Read.bit());
                    Some((copies, copies, None))
                }
                _ => None,
            },
        }
    }

    /// What a mount shows of this rule's files at its mount point, where no
    /// rule names them: a nullfs view of the rule's path, of a directory
    /// inside it or of one above it, or a snapshot of the startup disk. A
    /// read-only view counts as reading them, a writable one as everything.
    /// Cloning out of a snapshot is not counted: rules protect cloning by
    /// default, and Time Machine mounts snapshots of the startup disk.
    fn shown(
        &self,
        event: &Event,
        relation: Relation,
        snapshot: bool,
    ) -> Option<(u16, u16, Option<Operation>)> {
        let read = Operation::Read.bit();
        let view = if event.detail & MOUNT_NULLFS != 0 {
            relation != Relation::None
        } else {
            snapshot && self.startup
        };
        if !view {
            None
        } else if event.detail & MOUNT_READ_ONLY != 0 || snapshot {
            Some((self.ops & read, read, Some(Operation::Read)))
        } else {
            Some((self.ops, self.ops, Some(Operation::Mount)))
        }
    }

    /// A rename or hard link of a covered file whose result this rule does
    /// not cover, or would not be reported to the extension for.
    fn escapes(&self, event: &Event, target: &Target) -> bool {
        if !matches!(event.kind, EventKind::Rename | EventKind::Link) || target.role != Role::Source
        {
            return false;
        }
        let Some(to) = event.targets.iter().find(|t| t.role == Role::Destination) else {
            return true;
        };
        let to_path = Joined::new(to);
        !self.relation(&to_path, to.truncated).covered()
            || !self
                .watch
                .iter()
                .any(|prefix| to_path.starts_with_exact(prefix))
    }

    /// Component by component, as APFS compares names.
    fn relation(&self, path: &Joined, truncated: bool) -> Relation {
        let mut rule = self.components.iter();
        let mut matched = 0;
        for component in path.components() {
            let Some(name) = rule.next() else {
                return if self.subtree {
                    Relation::Below
                } else {
                    Relation::None
                };
            };
            if !name.matches(component) {
                return Relation::None;
            }
            matched += 1;
        }
        if matched == self.components.len() {
            // A cut path that ends here continues somewhere below or
            // beside: a subtree rule takes it.
            return if truncated && !self.subtree {
                Relation::None
            } else {
                Relation::Root
            };
        }
        if truncated || matched == 0 {
            Relation::None
        } else {
            Relation::Ancestor
        }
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

/// Whether the process's signing identity (team, signing identifier,
/// cdhash, platform) may be believed. Code of another team runs under a
/// process's identity when it loads that team's library, which library
/// validation prevents (`com.apple.security.cs.disable-library-validation`
/// keeps the hardened runtime but clears `CS_FORCED_LV`), or when another
/// process drives it through its task port, which the hardened runtime
/// without `get-task-allow` prevents. Such a process matches only a path
/// exception. Apple's platform binaries are trusted while valid and not
/// debugged.
fn signature_trusted(process: &Process) -> bool {
    let flags = process.codesigning_flags;
    let valid =
        flags & (CS_VALID | CS_SIGNED) == (CS_VALID | CS_SIGNED) && flags & CS_DEBUGGED == 0;
    let sealed = flags & CS_RUNTIME != 0
        && flags & (CS_REQUIRE_LV | CS_FORCED_LV) != 0
        && flags & (CS_GET_TASK_ALLOW | CS_INVALID_ALLOWED) == 0;
    valid && (process.platform_binary || sealed)
}

/// Another name for a mount point, a mounted directory or a new root,
/// through the Data volume's mount point.
enum Alias<'a> {
    /// As the rest of the system names it: `/System/Volumes/Data/Users/
    /// example` is `/Users/example`.
    Path(Target<'a>),
    /// The Data volume's mount point, `/System/Volumes` or `/System`: above
    /// every path on the Data volume, which holds every rule's path.
    AboveAll,
}

fn data_volume_alias<'a>(target: &Target<'a>) -> Option<Alias<'a>> {
    fn trimmed(path: &[u8]) -> &[u8] {
        let start = path.iter().position(|b| *b != b'/').unwrap_or(path.len());
        &path[start..]
    }
    if !target.name.is_empty() || !target.path.starts_with(b"/") {
        return None;
    }
    let mut rest = target.path;
    for (matched, expected) in DATA_VOLUME.iter().enumerate() {
        let next = trimmed(rest);
        if next.is_empty() {
            return (matched > 0).then_some(Alias::AboveAll);
        }
        let end = next.iter().position(|b| *b == b'/').unwrap_or(next.len());
        if !next[..end].eq_ignore_ascii_case(expected.as_bytes()) {
            return None;
        }
        rest = &next[end..];
    }
    if trimmed(rest).is_empty() {
        return Some(Alias::AboveAll);
    }
    Some(Alias::Path(Target {
        path: rest,
        ..*target
    }))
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
fn operations_for(kind: EventKind, target: &Target, detail: i32) -> u16 {
    use Operation as O;
    let new = !target.name.is_empty();
    let destination = target.role == Role::Destination;
    match kind {
        EventKind::Open => {
            let writes = detail & (FWRITE | O_TRUNC) != 0;
            let mut bits = 0;
            if writes {
                bits |= O::Write.bit();
            }
            if detail & O_TRUNC != 0 {
                bits |= O::Truncate.bit();
            }
            if detail & FREAD != 0 || !writes {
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
        EventKind::SetAttrlist => attribute_operations(detail as u32),
        // Judged by where they land and what they show, not by an
        // operation (see `watches`).
        EventKind::Mount | EventKind::Chroot => 0,
    }
}

/// What a setattrlist(2) call changes, from its common attributes. The
/// kernel raises no AUTH_SETACL or AUTH_SETEXTATTR for the ACL and Finder
/// information it sets, so this is the only event for them. Times and the
/// text encoding change nothing a rule protects; an empty list, or one with
/// any other bit, counts as everything setattrlist can change.
fn attribute_operations(common: u32) -> u16 {
    use Operation as O;
    let everything =
        O::Mode.bit() | O::Owner.bit() | O::Flags.bit() | O::Acl.bit() | O::Extattr.bit();
    if common == 0 {
        return everything;
    }
    let ignored = ATTR_CMN_SCRIPT
        | ATTR_CMN_CRTIME
        | ATTR_CMN_MODTIME
        | ATTR_CMN_CHGTIME
        | ATTR_CMN_ACCTIME
        | ATTR_CMN_BKUPTIME
        | ATTR_CMN_ADDEDTIME;
    let mapped = [
        (ATTR_CMN_FNDRINFO, O::Extattr.bit()),
        (ATTR_CMN_OWNERID | ATTR_CMN_GRPID, O::Owner.bit()),
        (ATTR_CMN_ACCESSMASK, O::Mode.bit()),
        (ATTR_CMN_FLAGS | ATTR_CMN_DATA_PROTECT_FLAGS, O::Flags.bit()),
        (ATTR_CMN_EXTENDED_SECURITY, O::Acl.bit()),
        // The owner's and group's UUIDs: ownership, and the ACL's subjects.
        (
            ATTR_CMN_UUID | ATTR_CMN_GRPUUID,
            O::Owner.bit() | O::Acl.bit(),
        ),
    ];
    let mut known = ignored;
    let mut bits = 0;
    for (mask, ops) in mapped {
        known |= mask;
        if common & mask != 0 {
            bits |= ops;
        }
    }
    if common & !known != 0 {
        return everything;
    }
    bits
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

    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.head
            .iter()
            .chain(self.separator)
            .chain(self.tail)
            .copied()
    }

    /// The names along the path.
    fn components(&self) -> impl Iterator<Item = &'a [u8]> {
        self.head
            .split(|b| *b == b'/')
            .chain(std::iter::once(self.tail))
            .filter(|c| !c.is_empty())
    }

    /// `/`, however many slashes.
    fn is_root(&self) -> bool {
        self.bytes().next() == Some(b'/') && self.components().next().is_none()
    }

    /// Byte for byte, as the kernel's watch list compares.
    fn starts_with_exact(&self, prefix: &[u8]) -> bool {
        prefix.len() <= self.len() && self.bytes().zip(prefix).all(|(a, b)| a == *b)
    }

    /// `point` (a path without a trailing `/`) or a path below it, byte for
    /// byte, as the kernel names paths below a mount point.
    fn is_at_or_below(&self, point: &[u8]) -> bool {
        self.starts_with_exact(point) && matches!(self.bytes().nth(point.len()), None | Some(b'/'))
    }

    /// `point` or a directory above it, component by component; not `/`.
    fn is_at_or_above(&self, point: &[u8]) -> bool {
        let mut below = point.split(|b| *b == b'/').filter(|c| !c.is_empty());
        let mut any = false;
        for component in self.components() {
            if below.next() != Some(component) {
                return false;
            }
            any = true;
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rule;

    const TEAM: &[u8] = b"ABCDE12345";
    /// A hardened, validly signed, library-validated process, as a
    /// Developer ID app with the hardened runtime runs (0x22010311).
    const SIGNED: u32 = CS_VALID | CS_SIGNED | CS_HARD | CS_KILL | CS_RUNTIME | CS_FORCED_LV;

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
            detail: flags,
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
        // Removing a directory above the root would let the root come
        // back in a case the kernel does not report.
        assert_eq!(unlink("/Users/example").decision, Decision::Deny);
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
            (E::Rename, &[source, fresh], O::Rename),
            (E::Rename, &[file("/Users/example/x"), existing], O::Delete),
            (E::Rename, &[file("/Users/example/x"), fresh], O::Create),
            (E::Truncate, &[source], O::Truncate),
            (E::Truncate, &[source], O::Write),
            (E::Link, &[source, fresh], O::Link),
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
            (E::SetAttrlist, &[source], O::Acl),
            (E::SetAttrlist, &[source], O::Extattr),
        ];
        for (kind, targets, op) in cases {
            let only = compile(vec![rule("r1", protected, Scope::Subtree, &[*op])]);
            let verdict = eval(&only, *kind, 0, tool(), targets);
            assert_eq!(verdict.decision, Decision::Deny, "{kind:?} under {op:?}");
            let done = targets
                .iter()
                .fold(0, |bits, t| bits | operations_for(*kind, t, 0));
            let others: Vec<O> = O::ALL.into_iter().filter(|o| done & o.bit() == 0).collect();
            // These move a covered file's content out: see the next test.
            let moves_out = *kind == E::ExchangeData
                || (*kind == E::Rename
                    && targets
                        .iter()
                        .any(|t| t.role == Role::Destination && t.name.is_empty()));
            if !others.is_empty() && !moves_out {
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
    fn exchanges_and_renames_onto_a_covered_file_count_as_everything_it_protects() {
        let secret = compile(vec![rule(
            "r1",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let key = Target::file(b"/Users/example/Secret/key", Role::Destination);
        let decoy = file("/Users/example/decoy");
        // exchangedata(2) moves the content to the other file.
        let swapped = eval(
            &secret,
            EventKind::ExchangeData,
            0,
            tool(),
            &[
                decoy,
                Target {
                    role: Role::Source,
                    ..key
                },
            ],
        );
        assert_eq!(swapped.decision, Decision::Deny);
        assert_eq!(swapped.operation, Some(Operation::Exchange));
        // A rename onto a covered file replaces it or, with RENAME_SWAP,
        // moves it out.
        let onto = eval(&secret, EventKind::Rename, 0, tool(), &[decoy, key]);
        assert_eq!(onto.decision, Decision::Deny);
        assert_eq!(onto.operation, Some(Operation::Rename));
        // A rename inside the tree to a new name stays allowed.
        assert_eq!(
            eval(
                &secret,
                EventKind::Rename,
                0,
                tool(),
                &[
                    Target {
                        role: Role::Source,
                        ..key
                    },
                    Target::new_name(b"/Users/example/Secret", b"key2")
                ]
            )
            .decision,
            Decision::Allow
        );

        // A rename that only changes the spelling of the rule's own name
        // reaches the kernel as a rename onto itself: the new name is not
        // known, so it may be one no rule matches.
        let keys = compile(vec![rule(
            "r1",
            "/Users/example/Projects/keys",
            Scope::Subtree,
            &[Operation::Write],
        )]);
        let path: &[u8] = b"/Users/example/Projects/keys";
        let respelled = eval(
            &keys,
            EventKind::Rename,
            0,
            tool(),
            &[
                Target::file(path, Role::Source),
                Target::file(path, Role::Destination),
            ],
        );
        assert_eq!(respelled.decision, Decision::Deny);
        // Reported with its new name, an equivalent spelling stays covered
        // and watched (the Kelvin sign is a K).
        let kelvin = eval(
            &keys,
            EventKind::Rename,
            0,
            tool(),
            &[
                Target::file(path, Role::Source),
                Target::new_name(b"/Users/example/Projects", "\u{212A}eys".as_bytes()),
            ],
        );
        assert_eq!(kelvin.decision, Decision::Allow);
        let write = |path: &'static str| {
            eval(&keys, EventKind::Open, FWRITE, tool(), &[file(path)]).decision
        };
        assert_eq!(
            write("/Users/example/Projects/\u{212A}eys/a"),
            Decision::Deny
        );
        assert_eq!(write("/Users/example/Projects/KEYS/a"), Decision::Deny);
    }

    #[test]
    fn names_match_as_apfs_compares_them() {
        let agents = compile(vec![rule(
            "r1",
            "/Users/example/Library/LaunchAgents",
            Scope::Subtree,
            &[Operation::Create, Operation::Write],
        )]);
        for (dir, name) in [
            (&b"/Users/example/Library"[..], "LaunchAgentſ"),
            (b"/Users/example/Library", "launchagents"),
            (b"/Users/example/Library", "LAUNCHAGENTS"),
        ] {
            let made = eval(
                &agents,
                EventKind::Create,
                0,
                tool(),
                &[Target::new_name(dir, name.as_bytes())],
            );
            assert_eq!(made.decision, Decision::Deny, "{name}");
        }
        let inside = eval(
            &agents,
            EventKind::Create,
            0,
            tool(),
            &[Target::new_name(
                "/Users/example/Library/LaunchAgentſ".as_bytes(),
                b"evil.plist",
            )],
        );
        assert_eq!(inside.decision, Decision::Deny);

        let contracts = compile(vec![rule(
            "r1",
            "/Users/example/Verträge",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let nfd = "/Users/example/Vertra\u{308}ge/key";
        assert_eq!(
            eval(&contracts, EventKind::Open, FREAD, tool(), &[file(nfd)]).decision,
            Decision::Deny
        );
        assert_eq!(
            eval(
                &contracts,
                EventKind::Open,
                FREAD,
                tool(),
                &[file("/Users/example/Vertrage/key")]
            )
            .decision,
            Decision::Allow
        );
    }

    #[test]
    fn mounting_over_a_protected_path_or_above_it_is_refused() {
        let mut allowed = rule(
            "r1",
            "/Users/example/.config/tool",
            Scope::Subtree,
            &[Operation::Write],
        );
        // No exception lets a process mount there: the program that mounts
        // is a system helper acting for whoever asked.
        allowed.allow_platform_binaries = true;
        allowed.allowed = vec!["team:ABCDE12345".parse().unwrap()];
        let mut audit = rule(
            "r2",
            "/Users/example/Notes",
            Scope::Subtree,
            &[Operation::Delete],
        );
        audit.mode = Mode::Audit;
        let rules = compile(vec![allowed, audit]);
        let mount =
            |point: &'static str| eval(&rules, EventKind::Mount, 0, shell_rm(), &[file(point)]);
        for point in [
            "/Users/example/.config/tool",
            "/Users/example/.config/tool/sub",
            "/Users/example/.config",
            "/Users/example",
            "/System/Volumes/Data/Users/example/.config",
            "/Users/example/.CONFIG/Tool",
        ] {
            let verdict = mount(point);
            assert_eq!(verdict.decision, Decision::Deny, "{point}");
            assert_eq!(verdict.operation, Some(Operation::Mount));
            assert!(!verdict.cache);
        }
        assert_eq!(
            eval(
                &rules,
                EventKind::Mount,
                0,
                tool(),
                &[file("/Users/example/.config")]
            )
            .decision,
            Decision::Deny
        );
        // An audit rule records it.
        assert_eq!(mount("/Users/example/Notes/x").decision, Decision::Audit);
        // Over the Data volume itself, what holds it, or the root, is above
        // every rule.
        for point in [
            "/",
            "/System/Volumes/Data",
            "/System/Volumes/Data/",
            "/System/Volumes",
            "/System",
        ] {
            assert_eq!(mount(point).decision, Decision::Deny, "{point}");
        }
        // Elsewhere, mounts go on.
        assert_eq!(mount("/Volumes/Archive").decision, Decision::Allow);
        assert_eq!(mount("/Users/example/Work").decision, Decision::Allow);
        assert_eq!(mount("/System/Volumes/Database").decision, Decision::Allow);
        assert_eq!(mount("/System/Volumes/VM").decision, Decision::Allow);
    }

    #[test]
    fn moving_or_removing_a_directory_above_a_protected_path_moves_it_out() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Projects/Keep",
            Scope::Subtree,
            &[Operation::Write],
        )]);
        let rename = |from: &'static str| {
            eval(
                &rules,
                EventKind::Rename,
                0,
                tool(),
                &[file(from), Target::new_name(b"/private/tmp", b"moved")],
            )
        };
        // Whatever the rule protects, moving the tree out of it escapes it.
        let moved = rename("/Users/example/Projects");
        assert_eq!(moved.decision, Decision::Deny);
        assert_eq!(moved.operation, Some(Operation::Rename));
        assert_eq!(rename("/Users/example").decision, Decision::Deny);
        assert_eq!(rename("/Users/example/Proj").decision, Decision::Allow);
        assert_eq!(
            rename("/Users/example/Projects/Other").decision,
            Decision::Allow
        );
        // A case-only rename keeps the path for evaluate() but not for the
        // kernel's byte-for-byte watch.
        let recased = eval(
            &rules,
            EventKind::Rename,
            0,
            tool(),
            &[
                file("/Users/example/Projects"),
                Target::new_name(b"/Users/example", b"projects"),
            ],
        );
        assert_eq!(recased.decision, Decision::Deny);
        // Removing an (empty) directory above lets it come back in another
        // case.
        let removed = eval(
            &rules,
            EventKind::Unlink,
            0,
            tool(),
            &[file("/Users/example/Projects")],
        );
        assert_eq!(removed.decision, Decision::Deny);
        assert_eq!(removed.operation, Some(Operation::Delete));
        // Other events on a directory above change nothing below it.
        assert_eq!(
            eval(
                &rules,
                EventKind::SetMode,
                0,
                tool(),
                &[file("/Users/example/Projects")]
            )
            .decision,
            Decision::Allow
        );
    }

    #[test]
    fn renames_and_links_that_leave_the_rule_count_as_everything_it_protects() {
        let secret = compile(vec![rule(
            "r1",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let key = file("/Users/example/Secret/key.txt");
        let outside = Target::new_name(b"/Users/example", b"k");
        let inside = Target::new_name(b"/Users/example/Secret", b"copy.txt");
        let link = eval(&secret, EventKind::Link, 0, tool(), &[key, outside]);
        assert_eq!(link.decision, Decision::Deny);
        assert_eq!(link.operation, Some(Operation::Link));
        let moved = eval(&secret, EventKind::Rename, 0, tool(), &[key, outside]);
        assert_eq!(moved.decision, Decision::Deny);
        assert_eq!(moved.operation, Some(Operation::Rename));
        // A new name the same rule covers keeps the file protected.
        assert_eq!(
            eval(&secret, EventKind::Link, 0, tool(), &[key, inside]).decision,
            Decision::Allow
        );
        assert_eq!(
            eval(&secret, EventKind::Rename, 0, tool(), &[key, inside]).decision,
            Decision::Allow
        );
        // A destination the kernel would not report (another case in a
        // directory above) escapes even though evaluate() folds case.
        let recased = Target::new_name(b"/USERS/example/Secret", b"key.txt");
        assert_eq!(
            eval(&secret, EventKind::Rename, 0, tool(), &[key, recased]).decision,
            Decision::Deny
        );

        let ledger = compile(vec![rule(
            "r1",
            "/Users/example/Ledger",
            Scope::Subtree,
            &[Operation::Write, Operation::Delete],
        )]);
        let book = file("/Users/example/Ledger/2026.csv");
        assert_eq!(
            eval(&ledger, EventKind::Link, 0, tool(), &[book, outside]).decision,
            Decision::Deny
        );

        // An exact rule covers one name: any other name leaves it, a
        // case-only rename of the file itself does not.
        let exact = compile(vec![rule(
            "r1",
            "/Users/example/Notes/today.md",
            Scope::Exact,
            &[Operation::Write],
        )]);
        let today = file("/Users/example/Notes/today.md");
        let rename_to = |name: &'static [u8]| {
            let to = Target::new_name(b"/Users/example/Notes", name);
            eval(&exact, EventKind::Rename, 0, tool(), &[today, to]).decision
        };
        assert_eq!(rename_to(b"old.md"), Decision::Deny);
        assert_eq!(rename_to(b"Today.md"), Decision::Allow);
    }

    #[test]
    fn cloning_a_directory_above_a_protected_path_copies_it() {
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Projects/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let copy = Target::new_name(b"/Users/example", b"Copy");
        for kind in [EventKind::Clone, EventKind::CopyFile] {
            let verdict = eval(
                &rules,
                kind,
                0,
                tool(),
                &[file("/Users/example/Projects"), copy],
            );
            assert_eq!(verdict.decision, Decision::Deny, "{kind:?}");
            assert_eq!(verdict.operation, Some(Operation::Read));
        }
        // A rule that protects neither reading nor cloning lets it be.
        let delete_only = compile(vec![rule(
            "r1",
            "/Users/example/Projects/Secret",
            Scope::Subtree,
            &[Operation::Delete],
        )]);
        assert_eq!(
            eval(
                &delete_only,
                EventKind::Clone,
                0,
                tool(),
                &[file("/Users/example/Projects"), copy]
            )
            .decision,
            Decision::Allow
        );
    }

    #[test]
    fn opening_with_o_trunc_writes_and_truncates() {
        let changes: Vec<Operation> = Operation::ALL
            .into_iter()
            .filter(|op| op.default_on())
            .collect();
        let default = compile(vec![rule(
            "r1",
            "/Users/example/Contracts",
            Scope::Subtree,
            &changes,
        )]);
        let target = [file("/Users/example/Contracts/a.pdf")];
        let open = |rules: &Compiled, flags| eval(rules, EventKind::Open, flags, tool(), &target);
        let emptied = open(&default, FREAD | O_TRUNC);
        assert_eq!(emptied.decision, Decision::Deny);
        assert_eq!(emptied.authorized_flags, 0);
        assert_eq!(open(&default, FREAD).decision, Decision::Allow);

        let truncate_only = compile(vec![rule(
            "r1",
            "/Users/example/Contracts",
            Scope::Subtree,
            &[Operation::Truncate],
        )]);
        let cleared = open(&truncate_only, FWRITE | O_TRUNC);
        assert_eq!(cleared.decision, Decision::Deny);
        assert_eq!(cleared.operation, Some(Operation::Truncate));
        assert!(!cleared.cache);
        // A plain read is allowed but not cached: the kernel would reuse the
        // answer for a later truncating open of the same file.
        let read = open(&truncate_only, FREAD);
        assert_eq!(read.decision, Decision::Allow);
        assert!(!read.cache);

        let reserved = Compiled::new(
            &RuleSet::default(),
            &["/Library/Application Support/Muster/FileGuard"],
        );
        let stored = [file(
            "/Library/Application Support/Muster/FileGuard/rules.json",
        )];
        let verdict = eval(
            &reserved,
            EventKind::Open,
            FREAD | O_TRUNC,
            shell_rm(),
            &stored,
        );
        assert_eq!(verdict.decision, Decision::Deny);
    }

    #[test]
    fn setattrlist_is_judged_by_the_attributes_it_sets() {
        let acl_only = compile(vec![rule(
            "r1",
            "/Users/example/Vault",
            Scope::Subtree,
            &[Operation::Acl, Operation::Extattr],
        )]);
        let target = [file("/Users/example/Vault/a")];
        let set = |rules: &Compiled, common: u32| {
            eval(
                rules,
                EventKind::SetAttrlist,
                common as i32,
                tool(),
                &target,
            )
        };
        let acl = set(&acl_only, ATTR_CMN_EXTENDED_SECURITY);
        assert_eq!(acl.decision, Decision::Deny);
        assert_eq!(acl.operation, Some(Operation::Acl));
        let finder = set(&acl_only, ATTR_CMN_FNDRINFO | ATTR_CMN_MODTIME);
        assert_eq!(finder.operation, Some(Operation::Extattr));
        assert_eq!(set(&acl_only, ATTR_CMN_UUID).decision, Decision::Deny);
        assert_eq!(
            set(&acl_only, ATTR_CMN_ACCESSMASK).decision,
            Decision::Allow
        );
        // Times alone change nothing a rule protects.
        let every = compile(vec![rule(
            "r1",
            "/Users/example/Vault",
            Scope::Subtree,
            &Operation::ALL,
        )]);
        assert_eq!(
            set(&every, ATTR_CMN_MODTIME | ATTR_CMN_ACCTIME).decision,
            Decision::Allow
        );
        assert_eq!(set(&every, ATTR_CMN_FLAGS).decision, Decision::Deny);
        // No list, other attribute groups (every bit) or an unknown bit
        // count as everything.
        assert_eq!(set(&acl_only, 0).decision, Decision::Deny);
        assert_eq!(set(&acl_only, u32::MAX).decision, Decision::Deny);
        assert_eq!(set(&acl_only, 0x8000_0000).decision, Decision::Deny);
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
    fn signature_exceptions_need_a_hardened_process() {
        let mut protected = rule(
            "r1",
            "/Users/example/Ledger",
            Scope::Subtree,
            &[Operation::Delete],
        );
        let hash = [0x11; 20];
        protected.allowed = vec![
            "team:ABCDE12345".parse().unwrap(),
            "signing:ABCDE12345:com.example.tool".parse().unwrap(),
            format!("cdhash:{}", "11".repeat(20)).parse().unwrap(),
        ];
        let rules = compile(vec![protected]);
        let target = [file("/Users/example/Ledger/a")];
        let unlink = |process| eval(&rules, EventKind::Unlink, 0, process, &target).decision;
        let with = |flags: u32| {
            let mut process = tool();
            process.cdhash = Some(&hash);
            process.codesigning_flags = flags;
            unlink(process)
        };
        // Flags measured on this Mac (csops): hardened Developer ID apps,
        // with library validation forced or required.
        assert_eq!(with(0x2201_0311), Decision::Allow);
        assert_eq!(with(0x2201_7B01), Decision::Allow);
        // Valid and signed, but anyone may inject a library into it.
        assert_eq!(with(CS_VALID | CS_SIGNED), Decision::Deny);
        assert_eq!(
            with(CS_VALID | CS_SIGNED | CS_HARD | CS_KILL),
            Decision::Deny
        );
        // Hardened runtime with disable-library-validation keeps
        // CS_RUNTIME, CS_HARD and CS_KILL but loads any team's library.
        assert_eq!(with(0x2201_1301), Decision::Deny);
        assert_eq!(with(0x2201_0301), Decision::Deny);
        // Library validation without the hardened runtime can be debugged.
        assert_eq!(with(0x2200_2201), Decision::Deny);
        // get-task-allow (a Debug build) lets another process drive it.
        assert_eq!(with(0x2201_1315), Decision::Deny);
        assert_eq!(with(SIGNED | CS_GET_TASK_ALLOW), Decision::Deny);
        assert_eq!(with(SIGNED | CS_INVALID_ALLOWED), Decision::Deny);
        assert_eq!(with(SIGNED | CS_DEBUGGED), Decision::Deny);
        // Apple's platform binaries are validated by the system.
        let mut rm = shell_rm();
        rm.codesigning_flags = CS_VALID | CS_SIGNED | CS_KILL;
        let mut platform = compile(vec![rule(
            "r1",
            "/Users/example/Ledger",
            Scope::Subtree,
            &[Operation::Delete],
        )]);
        platform.rules[0].allow_platform = true;
        assert_eq!(
            eval(&platform, EventKind::Unlink, 0, rm, &target).decision,
            Decision::Allow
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
        // Nor can another volume be mounted over it to swap the rules.
        for point in [
            "/Library/Application Support/Muster/FileGuard",
            "/Library/Application Support",
        ] {
            assert_eq!(
                eval(&rules, EventKind::Mount, 0, shell_rm(), &[file(point)]).decision,
                Decision::Deny,
                "{point}"
            );
        }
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
        let ancestors: Vec<&str> = rules
            .targets()
            .iter()
            .filter(|t| t.kind == MuteKind::AncestorLiteral)
            .map(|t| t.path.as_str())
            .collect();
        assert_eq!(
            ancestors,
            [
                "/System",
                "/System/Volumes",
                "/System/Volumes/Data",
                "/Users",
                "/Users/example",
                "/Users/example/Notes"
            ]
        );
        // Nothing to protect, nothing to watch.
        assert!(Compiled::new(&RuleSet::default(), &[]).targets().is_empty());
        let prefixes: Vec<&str> = rules
            .targets()
            .iter()
            .filter(|t| t.kind == MuteKind::Prefix)
            .map(|t| t.path.as_str())
            .collect();
        // Every spelling of each name's first three characters.
        assert_eq!(prefixes.len(), 16);
        assert!(prefixes.contains(&"/Users/example/Dee"));
        assert!(prefixes.contains(&"/Users/example/dEE"));
        assert!(prefixes.contains(&"/Users/example/Notes/tod"));
        // The kernel compares bytes; evaluate() compares names as APFS
        // does. Whatever evaluate() would cover, in any spelling, is
        // delivered.
        let delivered = |path: &str| prefixes.iter().any(|p| path.starts_with(p));
        for path in [
            "/Users/example/Deep",
            "/Users/example/deep",
            "/Users/example/DEEP/a/b",
            "/Users/example/Notes/today.md",
            "/Users/example/Notes/TODAY.MD",
        ] {
            assert!(delivered(path), "{path}");
        }
        // Siblings are delivered only when they share those characters.
        assert!(!delivered("/Users/example/Documents/a"));
        assert!(!delivered("/Users/example/Notes/other.md"));
        assert_eq!(rules.revision(), 3);
    }

    #[test]
    fn watch_prefixes_spell_every_equivalent_name() {
        let ssh = watch_prefixes("/Users/example/.ssh");
        for spelling in [".ss", ".SS", ".sS", ".ß", ".ẞ", ".sſ", ".ſs", ".ſſ"] {
            assert!(
                ssh.contains(&format!("/Users/example/{spelling}")),
                "{spelling} in {ssh:?}"
            );
        }
        let delivered = |prefixes: &[String], path: &str| {
            prefixes
                .iter()
                .any(|prefix| path.starts_with(prefix.as_str()))
        };
        for path in [
            "/Users/example/.ßh/id",
            "/Users/example/.ẞH",
            "/Users/example/.sſh",
        ] {
            assert!(delivered(&ssh, path), "{path}");
        }
        assert!(!delivered(&ssh, "/Users/example/.zshrc"));
        let zshenv = watch_prefixes("/Users/example/.zshenv");
        assert!(delivered(&zshenv, "/Users/example/.zſhenv"));
        assert_eq!(
            watch_prefixes("/Users/example/x"),
            ["/Users/example/X", "/Users/example/x"]
        );
        let archive = watch_prefixes("/Users/example/Ö-1 Archiv");
        for path in [
            "/Users/example/Ö-1 Archiv",
            "/Users/example/ö-1 archiv",
            "/Users/example/O\u{308}-1 Archiv",
        ] {
            assert!(delivered(&archive, path), "{path}");
        }
        assert!(!delivered(&archive, "/Users/example/O-1 Archiv"));
        // A name that begins with a combining mark: the whole directory.
        assert_eq!(
            watch_prefixes("/Users/example/\u{301}x"),
            ["/Users/example/"]
        );
        // An iota subscript typed before another accent still sorts after
        // it, onto the vowel.
        let ode = watch_prefixes("/Users/example/Documents/ᾨδεῖον");
        for path in [
            "/Users/example/Documents/ᾨδεῖον",
            "/Users/example/Documents/\u{1FF3}\u{313}δεῖον",
            "/Users/example/Documents/ω\u{345}\u{313}δεῖον/x",
        ] {
            assert!(delivered(&ode, path), "{path} in {ode:?}");
        }
        let rules = compile(vec![rule(
            "r1",
            "/Users/example/Documents/ᾨδεῖον",
            Scope::Subtree,
            &[Operation::Create],
        )]);
        let create = Target::new_name(
            b"/Users/example/Documents",
            "\u{1FF3}\u{313}δεῖον".as_bytes(),
        );
        assert_eq!(
            eval(&rules, EventKind::Create, 0, tool(), &[create]).decision,
            Decision::Deny
        );
    }

    #[test]
    fn unknown_raw_event_kinds_are_refused() {
        for kind in EventKind::ALL {
            assert_eq!(EventKind::from_raw(kind as u32), Some(kind));
        }
        assert_eq!(EventKind::from_raw(0), None);
        assert_eq!(EventKind::from_raw(19), None);
    }

    #[test]
    fn a_protected_path_or_one_above_it_cannot_become_a_root() {
        let mut keys = rule(
            "r1",
            "/Users/example/.config/tool",
            Scope::Subtree,
            &[Operation::Write],
        );
        keys.allow_platform_binaries = true;
        keys.allowed = vec!["team:ABCDE12345".parse().unwrap()];
        let rules = compile(vec![keys]);
        let chroot = |root: &'static str| eval(&rules, EventKind::Chroot, 0, tool(), &[file(root)]);
        for root in [
            "/Users/example/.config/tool",
            "/Users/example/.config/tool/sub",
            "/Users/example/.config",
            "/Users",
            "/Users/example/.CONFIG",
            // The Data volume's mount point and what holds it lie above
            // every rule.
            "/System/Volumes/Data",
            "/System/Volumes",
            "/System",
            "/System/Volumes/Data/Users/example",
        ] {
            let verdict = chroot(root);
            assert_eq!(verdict.decision, Decision::Deny, "{root}");
            assert_eq!(verdict.operation, Some(Operation::Chroot), "{root}");
            assert!(!verdict.cache);
        }
        // The root itself changes nothing, and elsewhere is fine.
        for root in [
            "/",
            "/private/tmp/jail",
            "/Users/example/Work",
            "/System/Library",
        ] {
            assert_eq!(chroot(root).decision, Decision::Allow, "{root}");
        }
        // The kernel delivers chroots of the directories above a rule and
        // of the Data volume's mount point.
        let literals: Vec<&str> = rules
            .targets()
            .iter()
            .filter(|t| t.kind == MuteKind::AncestorLiteral)
            .map(|t| t.path.as_str())
            .collect();
        for literal in [
            "/System",
            "/System/Volumes",
            "/System/Volumes/Data",
            "/Users",
            "/Users/example/.config",
        ] {
            assert!(literals.contains(&literal), "{literal} in {literals:?}");
        }
    }

    fn mounted(from: &'static str) -> Target<'static> {
        Target::file(from.as_bytes(), Role::Mounted)
    }

    /// How the extension describes an APFS snapshot mount.
    const SNAPSHOT: i32 = MOUNT_READ_ONLY | MOUNT_APFS;
    const TRANSLOCATED: i32 = MOUNT_READ_ONLY | MOUNT_NULLFS;
    const TIME_MACHINE: &str = "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data";

    fn backupd() -> Process<'static> {
        Process {
            executable: b"/System/Library/CoreServices/TimeMachine/backupd",
            signing_id: b"com.apple.backupd",
            ..shell_rm()
        }
    }

    fn lsd() -> Process<'static> {
        Process {
            executable: b"/usr/libexec/lsd",
            signing_id: b"com.apple.lsd",
            ..shell_rm()
        }
    }

    fn open(compiled: &Compiled, process: Process, path: &'static str) -> Verdict {
        eval(compiled, EventKind::Open, FREAD, process, &[file(path)])
    }

    #[test]
    fn mounting_a_snapshot_of_the_startup_disk_reads_every_rule_on_it() {
        let mut secret = rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        );
        secret.allowed = vec!["signing:platform:com.apple.backupd".parse().unwrap()];
        let changes = rule(
            "changes",
            "/Users/example/Notes",
            Scope::Subtree,
            &[Operation::Write, Operation::Clone],
        );
        let mut elsewhere = rule(
            "elsewhere",
            "/Volumes/Archive/Reports",
            Scope::Subtree,
            &[Operation::Read],
        );
        elsewhere.mode = Mode::Audit;
        let rules = compile(vec![secret, changes, elsewhere])
            .with_startup_volumes([b"/dev/disk3s5".as_slice()]);
        let mount = |process: Process<'static>, from: &'static str| {
            eval(
                &rules,
                EventKind::Mount,
                SNAPSHOT,
                process,
                &[file("/private/tmp/snap"), mounted(from)],
            )
        };
        let snapshot = "com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5";
        let verdict = mount(tool(), snapshot);
        assert_eq!(verdict.decision, Decision::Deny);
        assert_eq!(verdict.operation, Some(Operation::Read));
        assert_eq!(rules.rule_id(verdict.rule.unwrap()), "secret");
        assert_eq!(verdict.target, 1);
        assert_eq!(
            mount(tool(), "example@/dev/rdisk3s5").decision,
            Decision::Deny
        );
        // The rule's exceptions apply to reading through the snapshot.
        let backupd = Process {
            executable: b"/System/Library/CoreServices/TimeMachine/backupd",
            signing_id: b"com.apple.backupd",
            ..shell_rm()
        };
        assert_eq!(mount(backupd, snapshot).decision, Decision::Allow);
        // Other volumes' snapshots, and devices, show none of it.
        for from in [
            "example@/dev/disk9s1",
            "example@/dev/rdisk10s2s1",
            "/dev/disk3s5",
            "/dev/disk4s1",
        ] {
            assert_eq!(mount(tool(), from).decision, Decision::Allow, "{from}");
        }
        // A snapshot whose device is not spelled as the kernel spells
        // devices could be the startup disk's: it counts.
        for from in [
            "@/dev/disk3s5",
            "example@/dev//disk3s5",
            "example@/dev/./disk3s5",
            "example@/dev/disk03s5",
            "example@/private/tmp/d",
            "example@disk3s5",
            "example@/dev/disk3s",
        ] {
            assert_eq!(mount(tool(), from).decision, Decision::Deny, "{from}");
        }
        // Only APFS names a snapshot so; a share's user@server is none.
        assert_eq!(
            eval(
                &rules,
                EventKind::Mount,
                MOUNT_READ_ONLY,
                tool(),
                &[file("/private/tmp/snap"), mounted("//example@server/share")],
            )
            .decision,
            Decision::Allow
        );
        // Rules that leave reading alone do not stop Time Machine, even
        // though they protect cloning.
        let changes_only = compile(vec![rule(
            "changes",
            "/Users/example/Notes",
            Scope::Subtree,
            &[Operation::Write, Operation::Clone, Operation::Delete],
        )])
        .with_startup_volumes([b"/dev/disk3s5".as_slice()]);
        let verdict = eval(
            &changes_only,
            EventKind::Mount,
            SNAPSHOT,
            tool(),
            &[file("/private/tmp/snap"), mounted(snapshot)],
        );
        assert_eq!(verdict.decision, Decision::Allow);
        // Without knowing the startup disk, every snapshot could be of it.
        let unknown = compile(vec![rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        for from in [snapshot, "example@/dev/disk9s1"] {
            assert_eq!(
                eval(
                    &unknown,
                    EventKind::Mount,
                    SNAPSHOT,
                    tool(),
                    &[file("/private/tmp/snap"), mounted(from)]
                )
                .decision,
                Decision::Deny,
                "{from}"
            );
        }
    }

    #[test]
    fn a_nullfs_view_of_protected_files_reads_them_or_does_everything() {
        let mut secret = rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        );
        secret.mode = Mode::Audit;
        let notes = rule(
            "notes",
            "/Users/example/Notes",
            Scope::Subtree,
            &[Operation::Write],
        );
        let rules = compile(vec![secret, notes]);
        let mount = |detail: i32, from: &'static str| {
            eval(
                &rules,
                EventKind::Mount,
                detail,
                tool(),
                &[file("/private/var/folders/x/T/view"), mounted(from)],
            )
        };
        let read_only = MOUNT_NULLFS | MOUNT_READ_ONLY;
        // Of the path, a directory inside it or one above it.
        for from in [
            "/Users/example/Secret",
            "/Users/example/Secret/sub",
            "/Users/example",
            "/System/Volumes/Data/Users/example/Secret",
            "/System/Volumes/Data",
            "/",
        ] {
            let verdict = mount(read_only, from);
            assert_eq!(verdict.decision, Decision::Audit, "{from}");
            assert_eq!(verdict.operation, Some(Operation::Read), "{from}");
        }
        // A read-only view does not write; a writable one does everything.
        assert_eq!(
            mount(read_only, "/Users/example/Notes").decision,
            Decision::Allow
        );
        let writable = mount(MOUNT_NULLFS, "/Users/example/Notes");
        assert_eq!(writable.decision, Decision::Deny);
        assert_eq!(writable.operation, Some(Operation::Mount));
        // Elsewhere, and paths that are not nullfs directories, show nothing.
        assert_eq!(
            mount(read_only, "/Users/example/Work").decision,
            Decision::Allow
        );
        assert_eq!(
            mount(MOUNT_READ_ONLY, "/Users/example/Secret").decision,
            Decision::Allow
        );
    }

    #[test]
    fn an_exempt_snapshot_mount_is_followed_and_reads_through_it_are_judged() {
        let mut secret = rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        );
        secret.allowed = vec!["signing:platform:com.apple.backupd".parse().unwrap()];
        let notes = rule(
            "notes",
            "/Users/example/Notes",
            Scope::Subtree,
            &[Operation::Write],
        );
        let mut elsewhere = rule(
            "elsewhere",
            "/Volumes/Archive/Reports",
            Scope::Subtree,
            &[Operation::Read],
        );
        elsewhere.mode = Mode::Audit;
        let rules = compile(vec![secret, notes, elsewhere])
            .with_startup_volumes([b"/dev/disk3s5".as_slice()]);
        let from = "com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5";
        let targets = [file(TIME_MACHINE), mounted(from)];
        let event = Event {
            kind: EventKind::Mount,
            detail: SNAPSHOT,
            process: backupd(),
            targets: &targets,
        };
        assert_eq!(rules.evaluate(&event).decision, Decision::Allow);
        let shown = rules.view_of(&event).unwrap();
        let view = shown.view.clone().unwrap();
        assert_eq!(
            view,
            View {
                mount_point: TIME_MACHINE.as_bytes().into(),
                source: b"/".as_slice().into(),
                snapshot: true,
                read_only: true,
            }
        );
        // Refused to anyone the rule does not exempt.
        assert_eq!(rules.rule_id(shown.blocks.unwrap().0), "secret");
        assert_eq!(shown.blocks.unwrap().1, Operation::Read);

        let key = "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data/Users/example/Secret/key";
        // Not followed, the snapshot shows the file under a name no rule has.
        assert_eq!(open(&rules, tool(), key).decision, Decision::Allow);
        let following = rules.with_views(std::slice::from_ref(&view));
        assert_eq!(following.views().collect::<Vec<_>>(), [&view]);
        let read = open(&following, tool(), key);
        assert_eq!(read.decision, Decision::Deny);
        assert_eq!(read.operation, Some(Operation::Read));
        assert_eq!(following.rule_id(read.rule.unwrap()), "secret");
        // Through the Data volume's name for the same mount point too.
        let data_key = "/System/Volumes/Data/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data/Users/example/Secret/key";
        assert_eq!(open(&following, tool(), data_key).decision, Decision::Deny);
        // The rule's exceptions still apply; other files are not its.
        assert_eq!(open(&following, backupd(), key).decision, Decision::Allow);
        let other = open(
            &following,
            tool(),
            "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data/Users/example/Other",
        );
        assert_eq!(other.decision, Decision::Allow);
        assert!(other.cache);
        // Moving the mount point, or a directory above it, would move the
        // view out of the watch list: refused to whoever a rule the
        // snapshot shows does not exempt. Making it a root is refused as
        // for the files themselves.
        let rename = |process: Process<'static>, path: &'static str| {
            eval(
                &following,
                EventKind::Rename,
                0,
                process,
                &[file(path), Target::new_name(b"/Volumes", b"moved")],
            )
        };
        for path in [
            "/Volumes/com.apple.TimeMachine.localsnapshots",
            "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac",
            TIME_MACHINE,
        ] {
            assert_eq!(rename(tool(), path).decision, Decision::Deny, "{path}");
            // Time Machine cleans up after itself, even before the engine
            // has seen the snapshot unmounted.
            assert_eq!(rename(backupd(), path).decision, Decision::Allow, "{path}");
        }
        assert_eq!(rename(tool(), "/Volumes/Other").decision, Decision::Allow);
        let rmdir = eval(
            &following,
            EventKind::Unlink,
            0,
            backupd(),
            &[file(TIME_MACHINE)],
        );
        assert_eq!(rmdir.decision, Decision::Allow);
        let chroot = eval(
            &following,
            EventKind::Chroot,
            0,
            tool(),
            &[file(TIME_MACHINE)],
        );
        assert_eq!(chroot.decision, Decision::Deny);
        assert_eq!(
            eval(&following, EventKind::Chroot, 0, tool(), &[file("/")]).decision,
            Decision::Allow
        );
        // Mounting over the view, inside it or above it covers only the
        // view's names: the files keep their own paths.
        for point in [
            "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data/Users/example",
            TIME_MACHINE,
            "/Volumes/com.apple.TimeMachine.localsnapshots",
        ] {
            let over = eval(
                &following,
                EventKind::Mount,
                0,
                tool(),
                &[file(point), mounted("/dev/disk9s1")],
            );
            assert_eq!(over.decision, Decision::Allow, "{point}");
        }
        // Time Machine mounting a snapshot again where the engine still
        // follows the last one.
        let again = Event {
            process: backupd(),
            ..event
        };
        assert_eq!(following.evaluate(&again).decision, Decision::Allow);
        assert!(following.view_of(&again).unwrap().view.is_some());

        // The watch list takes in what the view shows of each rule on the
        // startup disk that protects reading (a snapshot cannot be
        // written), under both names of the mount point, and the
        // directories above it.
        let watched = |path: &str, kind: MuteKind| {
            following
                .targets()
                .iter()
                .any(|t| t.path == path && t.kind == kind)
        };
        for point in [
            TIME_MACHINE.to_string(),
            format!("/System/Volumes/Data{TIME_MACHINE}"),
        ] {
            assert!(watched(
                &format!("{point}/Users/example/Sec"),
                MuteKind::Prefix
            ));
            assert!(!watched(
                &format!("{point}/Users/example/Not"),
                MuteKind::Prefix
            ));
            assert!(watched(
                &format!("{point}/Users/example"),
                MuteKind::AncestorLiteral
            ));
            assert!(watched(&point, MuteKind::AncestorLiteral));
        }
        assert!(watched("/Volumes", MuteKind::AncestorLiteral));
        assert!(watched(
            "/Volumes/com.apple.TimeMachine.localsnapshots",
            MuteKind::AncestorLiteral
        ));
        assert!(
            !following
                .targets()
                .iter()
                .any(|t| t.path.contains("Data/Volumes/Archive")),
            "a snapshot of the startup disk shows no other volume"
        );
        // Without the view the list is the rules' own.
        assert_eq!(following.with_views(&[]).targets(), rules.targets());
    }

    #[test]
    fn an_exempt_nullfs_view_is_followed_and_judged_by_what_it_shows() {
        let lsd_exempt = || vec!["signing:platform:com.apple.lsd".parse().unwrap()];
        let mut secret = rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        );
        secret.allowed = lsd_exempt();
        let mut keys = rule(
            "keys",
            "/Users/example/Applications/Tool.app/Contents/Resources/keys",
            Scope::Subtree,
            &[Operation::Read],
        );
        keys.allowed = lsd_exempt();
        let mut bundle = rule(
            "bundle",
            "/Users/example/Applications/Other.app",
            Scope::Exact,
            &[Operation::Read],
        );
        bundle.allowed = lsd_exempt();
        let rules = compile(vec![secret, keys, bundle]);
        // App Translocation mounts on a fresh directory; nullfs shows the
        // app at `d/<its name>` below it.
        let point = "/private/var/folders/xy/example/T/AppTranslocation/0A1B2C3D";
        let at = |rest: &str| format!("{point}{rest}");
        let mount = |process: Process<'static>, from: &'static str| {
            let targets = [file(point), mounted(from)];
            let event = Event {
                kind: EventKind::Mount,
                detail: TRANSLOCATED,
                process,
                targets: &targets,
            };
            (rules.evaluate(&event), rules.view_of(&event))
        };
        // Translocating an app inside a rule: lsd is exempt, others not.
        let (verdict, shown) = mount(lsd(), "/Users/example/Secret/Tool.app");
        assert_eq!(verdict.decision, Decision::Allow);
        let shown = shown.unwrap();
        assert!(shown.blocks.is_some());
        let inside = shown.view.unwrap();
        assert_eq!(&inside.mount_point[..], point.as_bytes());
        assert_eq!(&inside.source[..], b"/Users/example/Secret/Tool.app");
        assert!(!inside.snapshot);
        let refused = mount(tool(), "/Users/example/Secret/Tool.app").0;
        assert_eq!(refused.decision, Decision::Deny);
        assert_eq!(refused.operation, Some(Operation::Read));
        // One that shows nothing a rule watches is not followed.
        assert!(mount(lsd(), "/Users/example/Work").1.is_none());
        // A source the engine cannot place counts as above every rule, and
        // is not followed.
        let (verdict, shown) = mount(tool(), "Secret");
        assert_eq!(verdict.decision, Decision::Deny);
        assert_eq!(shown.unwrap().view, None);
        assert_eq!(
            mount(tool(), "/Users/example/../example/Secret").0.decision,
            Decision::Deny
        );

        let following = rules.with_views(std::slice::from_ref(&inside));
        let binary = at("/d/Tool.app/Contents/MacOS/Tool");
        let open_at = |compiled: &Compiled, process: Process, path: &str| {
            eval(
                compiled,
                EventKind::Open,
                FREAD,
                process,
                &[Target::file(path.as_bytes(), Role::Source)],
            )
        };
        assert_eq!(
            open_at(&following, tool(), &binary).decision,
            Decision::Deny
        );
        assert_eq!(
            open_at(&following, lsd(), &binary).decision,
            Decision::Allow
        );
        // The kernel spells names below nullfs as the lookup did.
        assert_eq!(
            open_at(&following, tool(), &at("/D/tool.APP/Contents/MacOS/Tool")).decision,
            Decision::Deny
        );
        // Names the view does not have.
        for path in [
            at("/Contents/MacOS/Tool"),
            at("/d/Other.app/Contents/MacOS/Tool"),
            at("/dd/Tool.app/Contents/MacOS/Tool"),
        ] {
            assert_eq!(
                open_at(&following, tool(), &path).decision,
                Decision::Allow,
                "{path}"
            );
        }
        // The whole mount point is watched, under both of its names.
        let prefix = |compiled: &Compiled, path: &str| {
            compiled
                .targets()
                .iter()
                .any(|t| t.path == path && t.kind == MuteKind::Prefix)
        };
        assert!(prefix(&following, &at("/")));
        assert!(prefix(&following, &format!("/System/Volumes/Data{point}/")));
        // The mount point and `d` are above what the view shows.
        for path in [point.to_string(), at("/d")] {
            let moved = eval(
                &following,
                EventKind::Rename,
                0,
                tool(),
                &[
                    Target::file(path.as_bytes(), Role::Source),
                    Target::new_name(b"/private/tmp", b"moved"),
                ],
            );
            assert_eq!(moved.decision, Decision::Deny, "{path}");
            let chroot = eval(
                &following,
                EventKind::Chroot,
                0,
                tool(),
                &[Target::file(path.as_bytes(), Role::Source)],
            );
            assert_eq!(chroot.decision, Decision::Deny, "{path}");
        }
        // A read-only view shows only rules that protect reading: one that
        // protects only writing, and does not exempt lsd, does not keep lsd
        // from removing the mount point once it has unmounted the view.
        let mut secret = rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        );
        secret.allowed = lsd_exempt();
        let notes = rule(
            "notes",
            "/Users/example/Secret/Tool.app",
            Scope::Subtree,
            &[Operation::Write],
        );
        let mixed = compile(vec![secret, notes]).with_views(std::slice::from_ref(&inside));
        let rmdir = |process: Process<'static>| {
            eval(
                &mixed,
                EventKind::Unlink,
                0,
                process,
                &[Target::file(point.as_bytes(), Role::Source)],
            )
            .decision
        };
        assert_eq!(rmdir(lsd()), Decision::Allow);
        assert_eq!(rmdir(tool()), Decision::Deny);

        // A view of a directory above a rule: an app bundle with a
        // protected folder inside.
        let (verdict, shown) = mount(lsd(), "/Users/example/Applications/Tool.app");
        assert_eq!(verdict.decision, Decision::Allow);
        let above = shown.unwrap().view.unwrap();
        let following = rules.with_views(std::slice::from_ref(&above));
        assert_eq!(
            open_at(
                &following,
                tool(),
                &at("/d/Tool.app/Contents/Resources/keys/token")
            )
            .decision,
            Decision::Deny
        );
        assert_eq!(
            open_at(
                &following,
                tool(),
                &at("/d/Tool.app/Contents/Resources/other")
            )
            .decision,
            Decision::Allow
        );
        assert!(prefix(&following, &at("/")));
        // An exact rule on the source covers the name the view gives it.
        let (_, shown) = mount(lsd(), "/Users/example/Applications/Other.app");
        let exact = rules.with_views(&[shown.unwrap().view.unwrap()]);
        assert_eq!(
            open_at(&exact, tool(), &at("/d/Other.app")).decision,
            Decision::Deny
        );
        assert_eq!(
            open_at(&exact, tool(), &at("/d/Other.app/Contents/Info.plist")).decision,
            Decision::Allow
        );

        // A view of a directory another view shows is followed through
        // both.
        let snapshot = View {
            mount_point: b"/Volumes/snapshot".as_slice().into(),
            source: b"/".as_slice().into(),
            snapshot: true,
            read_only: true,
        };
        let nested = View {
            mount_point: b"/private/tmp/nested".as_slice().into(),
            source: b"/Volumes/snapshot/Users/example".as_slice().into(),
            snapshot: false,
            read_only: true,
        };
        let following = rules.with_views(&[snapshot, nested]);
        assert_eq!(
            open_at(
                &following,
                tool(),
                "/private/tmp/nested/d/example/Secret/key"
            )
            .decision,
            Decision::Deny
        );
        assert!(prefix(&following, "/private/tmp/nested/"));
        let moved = eval(
            &following,
            EventKind::Rename,
            0,
            tool(),
            &[
                file("/private/tmp/nested"),
                Target::new_name(b"/private/tmp", b"moved"),
            ],
        );
        assert_eq!(moved.decision, Decision::Deny);
        // Only the view at a mount point adds its paths: the mount point,
        // below it, and the directories above it.
        let added = following.view_targets(b"/private/tmp/nested/");
        assert!(
            added
                .iter()
                .any(|t| t.path == "/private/tmp/nested/" && t.kind == MuteKind::Prefix)
        );
        assert!(
            added
                .iter()
                .any(|t| t.path == "/private/tmp" && t.kind == MuteKind::AncestorLiteral)
        );
        assert!(!added.iter().any(|t| t.path.contains("snapshot")));
        assert!(following.view_targets(b"/private/tmp/other").is_empty());
    }

    #[test]
    fn views_the_engine_cannot_place_are_not_followed() {
        let rules = compile(vec![rule(
            "secret",
            "/Users/example/Secret",
            Scope::Subtree,
            &[Operation::Read],
        )]);
        let view = |point: &str, source: &str| View {
            mount_point: point.as_bytes().into(),
            source: source.as_bytes().into(),
            snapshot: false,
            read_only: true,
        };
        let following = rules.with_views(&[
            view("/", "/Users/example"),
            view("relative", "/Users/example"),
            view("/private/tmp/v", "Secret"),
            view("/private/tmp/r", "/"),
            view("/private/tmp/w/", "/System/Volumes/Data/Users/example/"),
        ]);
        let followed: Vec<&View> = following.views().collect();
        assert_eq!(followed.len(), 1);
        assert_eq!(&followed[0].mount_point[..], b"/private/tmp/w/");
        // The Data volume's name of the source is the firmlinked one.
        assert_eq!(
            open(&following, tool(), "/private/tmp/w/d/example/Secret/key").decision,
            Decision::Deny
        );
        // Each kind has its own slots: nullfs views do not take a
        // snapshot's.
        let nullfs = (0..MAX_NULLFS_VIEWS + 4)
            .map(|n| view(&format!("/private/tmp/v{n}"), "/Users/example"));
        let snapshots = (0..MAX_SNAPSHOT_VIEWS + 4).map(|n| View {
            mount_point: format!("/Volumes/s{n}").into_bytes().into(),
            source: b"/".as_slice().into(),
            snapshot: true,
            read_only: true,
        });
        let many: Vec<View> = nullfs.chain(snapshots).collect();
        let following = rules.with_views(&many);
        assert_eq!(following.views().count(), MAX_VIEWS);
        assert_eq!(
            following.views().filter(|v| v.snapshot).count(),
            MAX_SNAPSHOT_VIEWS
        );
    }
}
