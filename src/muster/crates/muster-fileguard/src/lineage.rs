//! The extension's process tree (ADR 0525): who started whom, and who each
//! process is, so that a rule's `tree:` entries can name an ancestor of the
//! process that touches a file.
//!
//! The extension feeds it Endpoint Security's fork, exec and exit
//! notifications, and fills in the processes that were running before it
//! started from the process table. A process that has exited stays while
//! a process it started is alive, so that a daemon's children keep their
//! ancestry after it exits. Processes are known by their pid and pid
//! version (the audit token's `val[7]`), which changes on every exec; one
//! filled in from the process table matches any version of its pid until
//! an event replaces it.

use std::collections::HashMap;

use crate::engine::Process;

/// The most ancestors an event is judged by; a deeper tree is cut there.
pub const MAX_DEPTH: usize = 64;
/// The most processes, exited ones kept for their children included. A
/// process started beyond it is not known, and a rule with a `tree:` entry
/// treats it as one whose ancestry is unknown.
pub const MAX_PROCESSES: usize = 32_768;

/// A process as the kernel identified it when it ran its executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub executable: Box<[u8]>,
    pub signing_id: Box<[u8]>,
    pub team_id: Box<[u8]>,
    pub cdhash: Option<[u8; 20]>,
    pub codesigning_flags: u32,
    pub platform_binary: bool,
}

impl Identity {
    pub fn of(process: &Process) -> Identity {
        Identity {
            executable: process.executable.into(),
            signing_id: process.signing_id.into(),
            team_id: process.team_id.into(),
            cdhash: process.cdhash.copied(),
            codesigning_flags: process.codesigning_flags,
            platform_binary: process.platform_binary,
        }
    }

    pub fn process(&self) -> Process<'_> {
        Process {
            executable: &self.executable,
            signing_id: &self.signing_id,
            team_id: &self.team_id,
            cdhash: self.cdhash.as_ref(),
            codesigning_flags: self.codesigning_flags,
            platform_binary: self.platform_binary,
        }
    }
}

/// A process as an audit token names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pid {
    pub pid: i32,
    /// Any version when None: a process filled in from the process table.
    pub version: Option<u32>,
}

impl Pid {
    pub fn new(pid: i32, version: u32) -> Pid {
        Pid {
            pid,
            version: Some(version),
        }
    }
}

#[derive(Debug)]
struct Node {
    pid: Pid,
    parent: Option<u64>,
    identity: Identity,
    alive: bool,
    children: u32,
}

#[derive(Debug, Default)]
pub struct Lineage {
    nodes: HashMap<u64, Node>,
    /// Each live pid's node.
    live: HashMap<i32, u64>,
    next: u64,
}

impl Lineage {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The live node of `pid`, when its version matches.
    fn find(&self, pid: Pid) -> Option<u64> {
        let key = *self.live.get(&pid.pid)?;
        let node = self.nodes.get(&key)?;
        let matches = match (node.pid.version, pid.version) {
            (Some(known), Some(asked)) => known == asked,
            _ => true,
        };
        matches.then_some(key)
    }

    fn insert(&mut self, pid: Pid, parent: Option<u64>, identity: Identity) {
        // A pid in use again: the earlier process is gone.
        if let Some(old) = self.live.get(&pid.pid).copied() {
            self.leave(old);
        }
        if self.nodes.len() >= MAX_PROCESSES {
            return;
        }
        let key = self.next;
        self.next += 1;
        if let Some(node) = parent.and_then(|p| self.nodes.get_mut(&p)) {
            node.children += 1;
        }
        self.nodes.insert(
            key,
            Node {
                pid,
                parent,
                identity,
                alive: true,
                children: 0,
            },
        );
        self.live.insert(pid.pid, key);
    }

    /// The node's process is gone: it goes too, unless it has children,
    /// and so do the exited ancestors it alone kept.
    fn leave(&mut self, key: u64) {
        let Some(node) = self.nodes.get_mut(&key) else {
            return;
        };
        if node.alive {
            node.alive = false;
            let pid = node.pid.pid;
            if self.live.get(&pid) == Some(&key) {
                self.live.remove(&pid);
            }
        }
        let mut next = Some(key);
        while let Some(key) = next {
            let Some(node) = self.nodes.get(&key) else {
                break;
            };
            if node.alive || node.children > 0 {
                break;
            }
            let parent = node.parent;
            self.nodes.remove(&key);
            next = parent.and_then(|p| {
                let node = self.nodes.get_mut(&p)?;
                node.children = node.children.saturating_sub(1);
                Some(p)
            });
        }
    }

    /// `child` forked from `parent`: the same executable, until it execs.
    /// A fork of a process the tree does not hold is not known either.
    pub fn fork(&mut self, child: Pid, parent: Pid) {
        let Some(from) = self.find(parent) else {
            return;
        };
        let identity = self.nodes[&from].identity.clone();
        self.insert(child, Some(from), identity);
    }

    /// The process `old` became `new` running `identity`; `parent` names
    /// its parent for a process the tree did not hold.
    pub fn exec(&mut self, old: Pid, new: Pid, parent: Pid, identity: Identity) {
        match self.find(old) {
            Some(key) => {
                let node = self.nodes.get_mut(&key).expect("found");
                node.pid = new;
                node.identity = identity;
            }
            None => {
                let parent = self.find(parent);
                self.insert(new, parent, identity);
            }
        }
    }

    pub fn exit(&mut self, pid: Pid) {
        if let Some(key) = self.find(pid) {
            self.leave(key);
        }
    }

    /// Fills in a process that was running before the tree started, its
    /// parent first; a pid the tree already holds keeps what events said.
    pub fn backfill(&mut self, pid: i32, parent: i32, identity: Identity) {
        if self.live.contains_key(&pid) {
            return;
        }
        let parent = (parent != pid)
            .then(|| {
                self.find(Pid {
                    pid: parent,
                    version: None,
                })
            })
            .flatten();
        self.insert(Pid { pid, version: None }, parent, identity);
    }

    /// The ancestors of `process` (its parent first) into `out`, up to
    /// launchd or the first one the tree does not hold, or None when
    /// neither it nor `parent` is in the tree.
    pub fn ancestors<'s>(
        &'s self,
        process: Pid,
        parent: Pid,
        out: &mut [Process<'s>; MAX_DEPTH],
    ) -> Option<usize> {
        let mut next = match self.find(process) {
            Some(key) => self.nodes[&key].parent,
            None => Some(self.find(parent)?),
        };
        let mut count = 0;
        while let Some(key) = next {
            if count == MAX_DEPTH {
                break;
            }
            let Some(node) = self.nodes.get(&key) else {
                break;
            };
            out[count] = node.identity.process();
            count += 1;
            next = node.parent;
        }
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(executable: &str) -> Identity {
        Identity {
            executable: executable.as_bytes().into(),
            ..Identity::default()
        }
    }

    fn chain(lineage: &Lineage, pid: Pid, parent: Pid) -> Option<Vec<String>> {
        let mut out = [Process::default(); MAX_DEPTH];
        let count = lineage.ancestors(pid, parent, &mut out)?;
        Some(
            out[..count]
                .iter()
                .map(|p| String::from_utf8_lossy(p.executable).into_owned())
                .collect(),
        )
    }

    #[test]
    fn a_child_knows_its_ancestors_after_they_exec_and_exit() {
        let mut tree = Lineage::default();
        tree.backfill(1, 0, named("/sbin/launchd"));
        tree.backfill(
            400,
            1,
            named("/Applications/iTerm.app/Contents/MacOS/iTerm2"),
        );
        // The terminal starts a shell, which runs a tool.
        tree.fork(Pid::new(500, 1), Pid::new(400, 7));
        tree.exec(
            Pid::new(500, 1),
            Pid::new(500, 2),
            Pid::new(400, 7),
            named("/bin/zsh"),
        );
        tree.fork(Pid::new(600, 1), Pid::new(500, 2));
        tree.exec(
            Pid::new(600, 1),
            Pid::new(600, 2),
            Pid::new(500, 2),
            named("/bin/cat"),
        );
        let expected = Some(vec![
            "/bin/zsh".to_string(),
            "/Applications/iTerm.app/Contents/MacOS/iTerm2".into(),
            "/sbin/launchd".into(),
        ]);
        assert_eq!(chain(&tree, Pid::new(600, 2), Pid::new(500, 2)), expected);
        // The shell exits; the tool keeps its ancestry while it runs.
        tree.exit(Pid::new(500, 2));
        assert_eq!(chain(&tree, Pid::new(600, 2), Pid::new(500, 2)), expected);
        // Once the tool exits too, both are gone.
        tree.exit(Pid::new(600, 2));
        assert_eq!(tree.len(), 2);
    }

    #[test]
    fn an_old_version_of_a_pid_is_not_its_new_process() {
        let mut tree = Lineage::default();
        tree.backfill(1, 0, named("/sbin/launchd"));
        tree.fork(Pid::new(700, 1), Pid::new(1, 1));
        tree.exec(
            Pid::new(700, 1),
            Pid::new(700, 2),
            Pid::new(1, 1),
            named("/usr/bin/a"),
        );
        // An event about the version before the exec finds nothing.
        assert_eq!(
            chain(&tree, Pid::new(700, 1), Pid::new(9, 9)),
            None,
            "neither the old version nor the parent is known"
        );
        assert_eq!(
            chain(&tree, Pid::new(700, 2), Pid::new(1, 1)),
            Some(vec!["/sbin/launchd".to_string()])
        );
    }

    #[test]
    fn an_unknown_process_is_judged_by_its_known_parent_or_not_at_all() {
        let mut tree = Lineage::default();
        tree.backfill(1, 0, named("/sbin/launchd"));
        tree.backfill(80, 1, named("/usr/libexec/sshd-session"));
        // A process the tree missed, whose parent it holds.
        assert_eq!(
            chain(&tree, Pid::new(900, 3), Pid::new(80, 5)),
            Some(vec![
                "/usr/libexec/sshd-session".to_string(),
                "/sbin/launchd".into()
            ])
        );
        // Neither known: unknown ancestry.
        assert_eq!(chain(&tree, Pid::new(901, 3), Pid::new(902, 5)), None);
        // A fork of an unknown process is not known either.
        tree.fork(Pid::new(903, 1), Pid::new(902, 5));
        assert_eq!(chain(&tree, Pid::new(903, 1), Pid::new(902, 5)), None);
    }

    #[test]
    fn a_reused_pid_does_not_inherit_the_exited_processs_place() {
        let mut tree = Lineage::default();
        tree.backfill(1, 0, named("/sbin/launchd"));
        tree.fork(Pid::new(50, 1), Pid::new(1, 1));
        tree.exec(
            Pid::new(50, 1),
            Pid::new(50, 2),
            Pid::new(1, 1),
            named("/usr/bin/old"),
        );
        tree.fork(Pid::new(51, 1), Pid::new(50, 2));
        tree.exit(Pid::new(50, 2));
        // pid 50 is used again by an unrelated process.
        tree.fork(Pid::new(50, 9), Pid::new(1, 1));
        tree.exec(
            Pid::new(50, 9),
            Pid::new(50, 10),
            Pid::new(1, 1),
            named("/usr/bin/new"),
        );
        assert_eq!(
            chain(&tree, Pid::new(51, 1), Pid::new(50, 2)),
            Some(vec!["/usr/bin/old".to_string(), "/sbin/launchd".into()])
        );
    }
}
