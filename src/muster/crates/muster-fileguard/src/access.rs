//! Who may change the extension's rules and see what they recorded.
//!
//! The extension runs as root and its rules apply to every account, while
//! Muster.app, which talks to it, can be started by any account on the Mac.
//! The app's signature says which program asks, not for whom, so the
//! extension also passes the asking account (the XPC peer's effective user
//! id, its GeneratedUID, and whether it is an administrator) and these
//! functions decide.

use crate::rules::RuleSet;

/// The account asking the extension over XPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    pub uid: u32,
    /// The account's GeneratedUID (`mbr_uid_to_uuid`), when the directory
    /// service knows it. A user id is reused after its account is deleted;
    /// the GeneratedUID is not.
    pub guid: Option<[u8; 16]>,
    /// A member of the `admin` group.
    pub admin: bool,
}

/// The account that manages the rules, stored next to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    /// None for a record made without one; then the user id alone names
    /// the account.
    pub guid: Option<[u8; 16]>,
}

impl Owner {
    /// `{"uid":N,"guid":"XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX"}`.
    pub fn to_json(self) -> Vec<u8> {
        let mut value = serde_json::json!({ "uid": self.uid });
        if let Some(guid) = self.guid {
            value["guid"] = format_guid(&guid).into();
        }
        let mut bytes = value.to_string().into_bytes();
        bytes.push(b'\n');
        bytes
    }

    /// None for anything but a well-formed record: see the caller.
    pub fn parse(bytes: &[u8]) -> Option<Owner> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let uid = value.get("uid")?.as_u64()?.try_into().ok()?;
        let guid = match value.get("guid") {
            None => None,
            Some(guid) => Some(parse_guid(guid.as_str()?)?),
        };
        Some(Owner { uid, guid })
    }
}

impl Caller {
    /// The same account as `owner`: its user id and, when both are known,
    /// its GeneratedUID.
    fn is(self, owner: Owner) -> bool {
        self.uid == owner.uid && (owner.guid.is_none() || owner.guid == self.guid)
    }

    /// Root, or an administrator that manages the rules or, while nobody
    /// does, any administrator. Only such a caller may replace the rules and
    /// see the records, which name other accounts' files and programs. An
    /// account that has stopped being an administrator keeps no control.
    pub fn may_manage(self, owner: Option<Owner>) -> bool {
        self.uid == 0 || (self.admin && owner.is_none_or(|owner| self.is(owner)))
    }

    /// Why [`Caller::may_manage`] refused, for the settings page.
    pub fn refusal(self, owner: Option<Owner>) -> String {
        match owner {
            Some(owner) if !self.is(owner) => format!(
                "这些规则由本机另一个账户（uid {}）管理，只有它或 root 可以修改",
                owner.uid
            ),
            _ => "只有管理员账户可以设置文件保护规则".into(),
        }
    }

    /// The account that manages the rules once this caller (already
    /// allowed) has applied `set`: the caller, unless it is root acting for
    /// whoever manages them, or the set is empty, which gives the rules up
    /// for any administrator to take.
    pub fn next_owner(self, owner: Option<Owner>, set: &RuleSet) -> Option<Owner> {
        if set.rules.is_empty() {
            None
        } else if self.uid == 0 {
            owner
        } else {
            Some(Owner {
                uid: self.uid,
                guid: self.guid,
            })
        }
    }
}

fn format_guid(guid: &[u8; 16]) -> String {
    let hex: String = guid.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn parse_guid(text: &str) -> Option<[u8; 16]> {
    let hex: Vec<u8> = text.bytes().filter(|b| *b != b'-').collect();
    if hex.len() != 32 || text.len() != 36 {
        return None;
    }
    let mut guid = [0; 16];
    for (byte, pair) in guid.iter_mut().zip(hex.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(guid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Mode, Operation, Others, Rule, Scope};

    fn rule(id: &str, path: &str) -> Rule {
        Rule {
            id: id.into(),
            path: path.into(),
            scope: Scope::Subtree,
            operations: vec![Operation::Write],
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

    const ROOT: Caller = Caller {
        uid: 0,
        guid: None,
        admin: true,
    };
    const OWNER: Caller = Caller {
        uid: 501,
        guid: Some([1; 16]),
        admin: true,
    };
    const OTHER_ADMIN: Caller = Caller {
        uid: 502,
        guid: Some([2; 16]),
        admin: true,
    };
    const STANDARD: Caller = Caller {
        uid: 503,
        guid: Some([3; 16]),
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
        assert_eq!(
            owner,
            Some(Owner {
                uid: 501,
                guid: Some([1; 16])
            })
        );
        assert!(OWNER.may_manage(owner));
        assert!(!OTHER_ADMIN.may_manage(owner));
        assert!(!STANDARD.may_manage(owner));
        assert!(OTHER_ADMIN.refusal(owner).contains("501"));
        assert!(ROOT.may_manage(owner));
    }

    #[test]
    fn root_keeps_the_owner_and_an_empty_set_gives_the_rules_up() {
        let set = RuleSet::new(2, vec![rule("r1", "/Users/example/Notes")]);
        let owner = OWNER.next_owner(None, &set);
        assert_eq!(ROOT.next_owner(owner, &set), owner);
        assert_eq!(ROOT.next_owner(None, &set), None);
        let empty = RuleSet::new(3, Vec::new());
        assert_eq!(OWNER.next_owner(owner, &empty), None);
        assert!(OTHER_ADMIN.may_manage(OWNER.next_owner(owner, &empty)));
    }

    #[test]
    fn the_owner_must_still_be_the_same_administrator() {
        let owner = Some(Owner {
            uid: 501,
            guid: Some([1; 16]),
        });
        // Demoted: the same account, no longer an administrator.
        let demoted = Caller {
            admin: false,
            ..OWNER
        };
        assert!(!demoted.may_manage(owner));
        assert!(demoted.refusal(owner).contains("管理员"));
        // A new account that was given the deleted owner's user id.
        for reused in [
            Caller {
                guid: Some([9; 16]),
                ..OWNER
            },
            Caller {
                guid: None,
                ..OWNER
            },
        ] {
            assert!(!reused.may_manage(owner));
            assert!(reused.refusal(owner).contains("另一个账户"));
        }
        // A record without a GeneratedUID names the account by user id.
        let legacy = Some(Owner {
            uid: 501,
            guid: None,
        });
        assert!(OWNER.may_manage(legacy));
        assert!(!OTHER_ADMIN.may_manage(legacy));
    }

    #[test]
    fn owner_records_round_trip_and_refuse_damage() {
        let owner = Owner {
            uid: 501,
            guid: Some([0xAB; 16]),
        };
        let json = owner.to_json();
        let text = String::from_utf8(json.clone()).unwrap();
        assert!(text.contains("\"guid\":\"ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB\""));
        assert!(text.contains("\"uid\":501"));
        assert_eq!(Owner::parse(&json), Some(owner));
        assert_eq!(
            Owner::parse(br#"{"uid":502}"#),
            Some(Owner {
                uid: 502,
                guid: None
            })
        );
        for bad in [
            &b"{not json"[..],
            br#"{"guid":"ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB"}"#,
            br#"{"uid":501,"guid":"ABAB"}"#,
            br#"{"uid":501,"guid":7}"#,
            br#"{"uid":-1}"#,
        ] {
            assert_eq!(Owner::parse(bad), None);
        }
    }
}
