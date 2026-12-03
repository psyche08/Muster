//! Who may change the extension's rules and see what they recorded.
//!
//! The extension runs as root and its rules apply to every account, while
//! Muster.app, which talks to it, can be started by any account on the Mac.
//! The app's signature says which program asks, not for whom, so the
//! extension also passes the asking account (the XPC peer's effective user
//! id, and whether it is an administrator) and these functions decide.

use crate::rules::RuleSet;

/// The account asking the extension over XPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    pub uid: u32,
    /// A member of the `admin` group.
    pub admin: bool,
}

impl Caller {
    /// Root, or the account that manages the rules; while nobody does, any
    /// administrator. Only such a caller may replace the rules and see the
    /// records, which name other accounts' files and programs.
    pub fn may_manage(self, owner: Option<u32>) -> bool {
        self.uid == 0
            || match owner {
                Some(owner) => owner == self.uid,
                None => self.admin,
            }
    }

    /// Why [`Caller::may_manage`] refused, for the settings page.
    pub fn refusal(self, owner: Option<u32>) -> String {
        match owner {
            Some(owner) => {
                format!("这些规则由本机另一个账户（uid {owner}）管理，只有它或 root 可以修改")
            }
            None => "只有管理员账户可以设置文件保护规则".into(),
        }
    }

    /// The account that manages the rules once this caller (already
    /// allowed) has applied `set`: the caller, unless it is root acting for
    /// whoever manages them, or the set is empty, which gives the rules up
    /// for any administrator to take.
    pub fn next_owner(self, owner: Option<u32>, set: &RuleSet) -> Option<u32> {
        if set.rules.is_empty() {
            None
        } else if self.uid == 0 {
            owner
        } else {
            Some(self.uid)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Mode, Operation, Rule, Scope};

    fn rule(id: &str, path: &str) -> Rule {
        Rule {
            id: id.into(),
            path: path.into(),
            scope: Scope::Subtree,
            operations: vec![Operation::Write],
            mode: Mode::Block,
            allowed: Vec::new(),
            allow_platform_binaries: false,
            note: String::new(),
        }
    }

    const ROOT: Caller = Caller {
        uid: 0,
        admin: true,
    };
    const OWNER: Caller = Caller {
        uid: 501,
        admin: true,
    };
    const OTHER_ADMIN: Caller = Caller {
        uid: 502,
        admin: true,
    };
    const STANDARD: Caller = Caller {
        uid: 503,
        admin: false,
    };

    #[test]
    fn the_first_administrator_to_apply_manages_the_rules() {
        assert!(OWNER.may_manage(None));
        assert!(OTHER_ADMIN.may_manage(None));
        assert!(!STANDARD.may_manage(None));
        assert!(STANDARD.refusal(None).contains("管理员"));
        let set = RuleSet::new(1, vec![rule("r1", "/Users/example/Notes")]);
        let owner = OWNER.next_owner(None, &set);
        assert_eq!(owner, Some(501));
        assert!(OWNER.may_manage(owner));
        assert!(!OTHER_ADMIN.may_manage(owner));
        assert!(!STANDARD.may_manage(owner));
        assert!(OTHER_ADMIN.refusal(owner).contains("501"));
        assert!(ROOT.may_manage(owner));
    }

    #[test]
    fn root_keeps_the_owner_and_an_empty_set_gives_the_rules_up() {
        let set = RuleSet::new(2, vec![rule("r1", "/Users/example/Notes")]);
        assert_eq!(ROOT.next_owner(Some(501), &set), Some(501));
        assert_eq!(ROOT.next_owner(None, &set), None);
        let empty = RuleSet::new(3, Vec::new());
        assert_eq!(OWNER.next_owner(Some(501), &empty), None);
        assert!(OTHER_ADMIN.may_manage(OWNER.next_owner(Some(501), &empty)));
    }
}
