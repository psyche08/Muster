//! Reading another tool's file access policy as rules (ADR 0023): MSanta's
//! consumer policy (`consumer-policy.json`, schema versions 1 to 4, as its
//! Policy Center saves and exports it), or a rule set Muster saved.
//!
//! An MSanta policy becomes one rule per protected path, all with the
//! policy's name and settings, which the settings page edits as one
//! policy. Its block and allow lists keep their order of precedence and
//! their process-tree scope. What Muster cannot say is left out and named:
//! an entry that needs an ancestor condition (`ancestor`), or one that
//! names a process by fields no single Muster entry combines.
//!
//! The rules come back unchecked and without ids: the settings page
//! resolves their paths on this Mac, numbers them and checks them as it
//! does a rule typed in.

use serde::Deserialize;

use crate::rules::{Allowed, FORMAT, Listed, Mode, Operation, Others, Rule, RuleSet, Scope};

/// What an import found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub rules: Vec<Rule>,
    /// What was left out, and why, for the settings page.
    pub skipped: Vec<String>,
}

/// Reads `bytes` as a Muster rule set or an MSanta consumer policy.
pub fn import_policy(bytes: &[u8]) -> Result<Imported, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("无法读取策略文件：{e}"))?;
    if value.get("format").and_then(|f| f.as_str()) == Some(FORMAT) {
        let set = RuleSet::parse(bytes).map_err(|e| e.message)?;
        return Ok(Imported {
            rules: set.rules,
            skipped: Vec::new(),
        });
    }
    if value.get("schemaVersion").is_some() || value.get("policies").is_some() {
        let document: Document =
            serde_json::from_value(value).map_err(|e| format!("无法读取 MSanta 策略：{e}"))?;
        return from_msanta(document);
    }
    Err(
        "不是 Muster 的规则，也不是 MSanta 的策略文件（consumer-policy.json 或策略中心导出的文件）"
            .into(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    #[serde(default)]
    schema_version: Option<u32>,
    #[serde(default)]
    policies: Vec<Policy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Policy {
    #[serde(default)]
    name: String,
    #[serde(default = "enabled")]
    is_enabled: bool,
    #[serde(default)]
    enforcement: Option<String>,
    #[serde(default)]
    protected_paths: Vec<ProtectedPath>,
    #[serde(default)]
    deny_processes: Vec<Matcher>,
    #[serde(default)]
    allow_processes: Vec<Matcher>,
    /// Schema version 1: one list, which `action` makes a block or an
    /// allow list of accessors.
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    processes: Vec<Matcher>,
}

fn enabled() -> bool {
    true
}

#[derive(Deserialize)]
struct ProtectedPath {
    path: String,
    #[serde(default, rename = "match")]
    matching: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Matcher {
    #[serde(default)]
    binary_path: Option<String>,
    #[serde(default, rename = "signingID")]
    signing_id: Option<String>,
    #[serde(default, rename = "teamID")]
    team_id: Option<String>,
    #[serde(default)]
    cdhash: Option<String>,
    #[serde(default)]
    platform_binary: bool,
    #[serde(default)]
    ancestor: Option<serde_json::Value>,
    #[serde(default)]
    scope: Option<String>,
}

/// What one MSanta matcher is in Muster's terms.
enum Entry {
    Listed(Listed),
    /// Any Apple platform binary.
    Platform {
        tree: bool,
    },
}

impl Matcher {
    fn describe(&self) -> String {
        let fields = [
            ("binaryPath", &self.binary_path),
            ("signingID", &self.signing_id),
            ("teamID", &self.team_id),
            ("cdhash", &self.cdhash),
        ];
        let mut parts: Vec<String> = fields
            .iter()
            .filter_map(|(name, value)| value.as_ref().map(|v| format!("{name}={v}")))
            .collect();
        if self.platform_binary {
            parts.push("platformBinary".into());
        }
        parts.join(" ")
    }

    fn entry(&self) -> Result<Entry, String> {
        if self.ancestor.is_some() {
            return Err(format!(
                "{}：带祖先进程条件（ancestor），Muster 不支持这种写法",
                self.describe()
            ));
        }
        let tree = self.scope.as_deref() == Some("processTree");
        let present = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        let text = |v: &Option<String>| v.as_deref().unwrap_or_default().trim().to_string();
        let (path, signing, team, cdhash) = (
            present(&self.binary_path),
            present(&self.signing_id),
            present(&self.team_id),
            present(&self.cdhash),
        );
        let written = match (path, signing, team, cdhash, self.platform_binary) {
            // A cdhash names the code itself, whatever else the entry says.
            (_, _, _, true, _) => format!("cdhash:{}", text(&self.cdhash).to_ascii_lowercase()),
            (false, true, true, false, false) => {
                format!("signing:{}:{}", text(&self.team_id), text(&self.signing_id))
            }
            (false, true, false, false, true) => {
                format!("signing:platform:{}", text(&self.signing_id))
            }
            (false, false, true, false, false) => format!("team:{}", text(&self.team_id)),
            (true, false, false, false, false) => format!("path:{}", text(&self.binary_path)),
            (false, false, false, false, true) => return Ok(Entry::Platform { tree }),
            _ => {
                return Err(format!(
                    "{}：Muster 的一项只能写团队、签名标识、可执行文件路径或 cdhash 中的一种",
                    self.describe()
                ));
            }
        };
        let who: Allowed = written
            .parse()
            .map_err(|e: crate::rules::RuleError| format!("{}：{}", self.describe(), e.message))?;
        Ok(Entry::Listed(Listed { who, tree }))
    }
}

fn from_msanta(document: Document) -> Result<Imported, String> {
    if let Some(version) = document.schema_version
        && !(1..=4).contains(&version)
    {
        return Err(format!("MSanta 策略版本 {version} 不受支持（支持 1 到 4）"));
    }
    let mut imported = Imported::default();
    for (index, policy) in document.policies.into_iter().enumerate() {
        let name: String = match policy.name.trim() {
            "" => format!("MSanta {}", index + 1),
            name => name.chars().take(crate::rules::MAX_POLICY_NAME).collect(),
        };
        let mut refused = Vec::new();
        let mut allowed = Vec::new();
        let mut allow_platform = false;
        let legacy = policy.action.as_deref();
        let (deny, allow) = match legacy {
            Some("deny") => (policy.processes, Vec::new()),
            Some(_) => (Vec::new(), policy.processes),
            None => (policy.deny_processes, policy.allow_processes),
        };
        for (matchers, list, blocking) in [(deny, &mut refused, true), (allow, &mut allowed, false)]
        {
            for matcher in matchers {
                match matcher.entry() {
                    Ok(Entry::Listed(listed)) => list.push(listed),
                    Ok(Entry::Platform { tree: false }) if !blocking => allow_platform = true,
                    Ok(Entry::Platform { .. }) => imported.skipped.push(format!(
                        "{name}：{}：Muster 只能允许直接访问文件的 Apple 系统程序",
                        matcher.describe()
                    )),
                    Err(why) => imported.skipped.push(format!("{name}：{why}")),
                }
            }
        }
        let others = if allowed.is_empty() && !allow_platform {
            Others::Allow
        } else {
            Others::Block
        };
        let mode = match policy.enforcement.as_deref() {
            Some("monitor") => Mode::Audit,
            _ => Mode::Block,
        };
        if policy.protected_paths.is_empty() {
            imported.skipped.push(format!("{name}：没有受保护的路径"));
        }
        for protected in policy.protected_paths {
            let path = protected.path.trim();
            let path = path.strip_suffix('/').unwrap_or(path).to_string();
            let scope = match protected.matching.as_deref() {
                Some("exact") => Scope::Exact,
                _ => Scope::Subtree,
            };
            imported.rules.push(Rule {
                id: String::new(),
                policy: name.clone(),
                path,
                scope,
                operations: Operation::ALL.to_vec(),
                mode,
                disabled: !policy.is_enabled,
                others,
                refused: refused.clone(),
                allowed: allowed.clone(),
                allow_platform_binaries: allow_platform,
                notes: Default::default(),
                note: String::new(),
            });
        }
    }
    if imported.rules.is_empty() {
        return Err("策略文件里没有可导入的受保护路径".into());
    }
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A policy shaped like MSanta's Policy Center writes it; the teams
    /// and paths are made up.
    const POLICY: &str = r#"{
      "schemaVersion": 4,
      "revision": 3,
      "policies": [{
        "id": "6C4A1E80-0000-4000-8000-000000000001",
        "name": "Agents",
        "isEnabled": true,
        "enforcement": "enforce",
        "protectedPaths": [
          {"id": "6C4A1E80-0000-4000-8000-000000000002", "path": "/Users/example/.claude/", "match": "prefix"},
          {"id": "6C4A1E80-0000-4000-8000-000000000003", "path": "/Users/example/notes.txt", "match": "exact"}
        ],
        "denyProcesses": [
          {"id": "6C4A1E80-0000-4000-8000-000000000004", "teamID": "ZZZZZ99999", "scope": "processTree"},
          {"id": "6C4A1E80-0000-4000-8000-000000000005", "binaryPath": "/usr/local/bin/sync", "scope": "processTree"}
        ],
        "allowProcesses": [
          {"id": "6C4A1E80-0000-4000-8000-000000000006", "teamID": "ABCDE12345", "scope": "processTree"},
          {"id": "6C4A1E80-0000-4000-8000-000000000007", "signingID": "com.apple.cat", "platformBinary": true, "scope": "actor"},
          {"id": "6C4A1E80-0000-4000-8000-000000000008", "teamID": "ABCDE12345", "binaryPath": "/x", "scope": "actor"},
          {"id": "6C4A1E80-0000-4000-8000-000000000009", "teamID": "ABCDE12345", "scope": "actor",
           "ancestor": {"teamID": "ZZZZZ99999", "maxDepth": 2}}
        ]
      }],
      "executionRules": []
    }"#;

    #[test]
    fn an_msanta_policy_becomes_one_rule_per_path_with_its_lists() {
        let imported = import_policy(POLICY.as_bytes()).unwrap();
        assert_eq!(imported.rules.len(), 2);
        let first = &imported.rules[0];
        assert_eq!(first.policy, "Agents");
        assert_eq!(first.path, "/Users/example/.claude");
        assert_eq!(first.scope, Scope::Subtree);
        assert_eq!(imported.rules[1].scope, Scope::Exact);
        assert_eq!(first.mode, Mode::Block);
        assert_eq!(first.others, Others::Block);
        assert_eq!(first.operations, Operation::ALL);
        let written = |list: &[Listed]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            written(&first.refused),
            ["tree:team:ZZZZZ99999", "tree:path:/usr/local/bin/sync"]
        );
        assert_eq!(
            written(&first.allowed),
            ["tree:team:ABCDE12345", "signing:platform:com.apple.cat"]
        );
        // The two entries Muster cannot say are named.
        assert_eq!(imported.skipped.len(), 2, "{:?}", imported.skipped);
        assert!(imported.skipped[0].contains("binaryPath=/x"));
        assert!(imported.skipped[1].contains("ancestor"));
        // Numbered, the rules are valid and one policy.
        let mut rules = imported.rules;
        for (n, rule) in rules.iter_mut().enumerate() {
            rule.id = format!("r{}", n + 1);
        }
        let set = RuleSet::new(1, rules).normalize().unwrap();
        assert!(set.rules[0].same_policy(&set.rules[1]));
    }

    #[test]
    fn a_policy_with_only_a_block_list_lets_everyone_else_through() {
        let policy = r#"{"schemaVersion": 4, "policies": [{
            "name": "Block one", "enforcement": "monitor",
            "protectedPaths": [{"path": "/Users/example/.codex", "match": "prefix"}],
            "denyProcesses": [{"teamID": "ZZZZZ99999", "scope": "actor"}]
        }]}"#;
        let rule = &import_policy(policy.as_bytes()).unwrap().rules[0];
        assert_eq!(rule.others, Others::Allow);
        assert_eq!(rule.mode, Mode::Audit);
        assert_eq!(rule.refused[0].to_string(), "team:ZZZZZ99999");
    }

    #[test]
    fn a_schema_one_policy_keeps_its_action() {
        let policy = r#"{"schemaVersion": 1, "policies": [{
            "id": "6C4A1E80-0000-4000-8000-000000000001",
            "name": "Old", "isEnabled": false, "action": "deny", "enforcement": "enforce",
            "protectedPaths": [{"path": "/Users/example/Old", "match": "prefix"}],
            "processes": [{"teamID": "ZZZZZ99999"}]
        }]}"#;
        let rule = &import_policy(policy.as_bytes()).unwrap().rules[0];
        assert!(rule.disabled);
        assert_eq!(rule.others, Others::Allow);
        assert_eq!(rule.refused[0].to_string(), "team:ZZZZZ99999");
    }

    #[test]
    fn other_files_are_refused_with_a_reason() {
        assert!(import_policy(b"{}").unwrap_err().contains("MSanta"));
        assert!(import_policy(b"not json").is_err());
        let future = br#"{"schemaVersion": 9, "policies": []}"#;
        assert!(import_policy(future).unwrap_err().contains('9'));
    }
}
