//! The file access policy as a configuration profile (ADR 0501).
//!
//! A profile installed in System Settings › Device Management delivers the
//! rule set to the extension as a forced managed preference: domain
//! [`POLICY_DOMAIN`], key [`POLICY_KEY`], the rule set's stored JSON as a
//! string. The extension reads it as root, applies it in place of rules
//! changed from the app, and drops it when the profile is removed. Profile
//! payloads that grant permissions or allow system extensions only take
//! effect from an MDM server, so the profile carries the policy alone.
//!
//! Its identifiers are fixed: installing a newer profile replaces the
//! older one instead of adding a second policy.

use crate::rules::RuleSet;

/// The managed preference domain the extension reads.
pub const POLICY_DOMAIN: &str = "dev.linsheng.muster.fileguard";
/// The key that holds the rule set's stored JSON.
pub const POLICY_KEY: &str = "FileAccessPolicy";
/// The profile's identifier; a profile with the same one replaces it.
pub const PROFILE_IDENTIFIER: &str = "dev.linsheng.muster.fileguard.policy";
const PROFILE_UUID: &str = "6109A100-14DA-4A80-B4A8-11C52985FA73";
const PAYLOAD_IDENTIFIER: &str = "dev.linsheng.muster.fileguard.policy.preferences";
const PAYLOAD_UUID: &str = "F669BCC9-A12D-4E08-AC90-87EDC2DEC18E";

/// A `.mobileconfig` that forces `set` as the file access policy, under
/// the name and description System Settings shows (in the display
/// language: the caller's).
pub fn policy_profile(set: &RuleSet, name: &str, description: &str) -> Vec<u8> {
    let policy = String::from_utf8_lossy(&set.to_json()).into_owned();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>PayloadContent</key>
	<array>
		<dict>
			<key>PayloadContent</key>
			<dict>
				<key>{domain}</key>
				<dict>
					<key>Forced</key>
					<array>
						<dict>
							<key>mcx_preference_settings</key>
							<dict>
								<key>{key}</key>
								<string>{policy}</string>
							</dict>
						</dict>
					</array>
				</dict>
			</dict>
			<key>PayloadDisplayName</key>
			<string>{name}</string>
			<key>PayloadIdentifier</key>
			<string>{payload_identifier}</string>
			<key>PayloadType</key>
			<string>com.apple.ManagedClient.preferences</string>
			<key>PayloadUUID</key>
			<string>{payload_uuid}</string>
			<key>PayloadVersion</key>
			<integer>1</integer>
		</dict>
	</array>
	<key>PayloadDescription</key>
	<string>{description}</string>
	<key>PayloadDisplayName</key>
	<string>{name}</string>
	<key>PayloadIdentifier</key>
	<string>{identifier}</string>
	<key>PayloadOrganization</key>
	<string>Muster</string>
	<key>PayloadRemovalDisallowed</key>
	<false/>
	<key>PayloadScope</key>
	<string>System</string>
	<key>PayloadType</key>
	<string>Configuration</string>
	<key>PayloadUUID</key>
	<string>{uuid}</string>
	<key>PayloadVersion</key>
	<integer>1</integer>
</dict>
</plist>
"#,
        domain = POLICY_DOMAIN,
        key = POLICY_KEY,
        policy = escape(&policy),
        name = escape(name),
        description = escape(description),
        payload_identifier = PAYLOAD_IDENTIFIER,
        payload_uuid = PAYLOAD_UUID,
        identifier = PROFILE_IDENTIFIER,
        uuid = PROFILE_UUID,
    )
    .into_bytes()
}

/// Text for a property list `<string>`: the XML specials escaped, and the
/// control characters XML 1.0 cannot carry left out (a rule's note is the
/// only free text, and its validation already refuses them).
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Mode, Operation, Rule, Scope};

    fn set() -> RuleSet {
        RuleSet::new(
            3,
            vec![Rule {
                id: "r1".into(),
                path: "/Users/example/Contracts & <Drafts>".into(),
                scope: Scope::Subtree,
                operations: vec![Operation::Write, Operation::Delete],
                mode: Mode::Block,
                allowed: Vec::new(),
                allow_platform_binaries: false,
                note: "keep \"these\"".into(),
            }],
        )
    }

    /// The `<string>` under the policy key, unescaped.
    fn policy(profile: &str) -> String {
        let start = profile
            .find(&format!("<key>{POLICY_KEY}</key>"))
            .and_then(|at| profile[at..].find("<string>").map(|s| at + s + 8))
            .unwrap();
        let end = start + profile[start..].find("</string>").unwrap();
        profile[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    }

    #[test]
    fn the_profile_forces_the_rule_set_under_the_policy_key() {
        let profile = String::from_utf8(policy_profile(&set(), "Policy", "Rules")).unwrap();
        assert!(profile.contains("<string>com.apple.ManagedClient.preferences</string>"));
        assert!(profile.contains(&format!("<key>{POLICY_DOMAIN}</key>")));
        assert!(profile.contains("<key>Forced</key>"));
        assert!(profile.contains("<string>System</string>"));
        assert!(!profile.contains("Contracts & <Drafts>"));
        let carried = RuleSet::parse(policy(&profile).as_bytes()).unwrap();
        assert_eq!(carried, set().normalize().unwrap());
    }

    #[test]
    fn every_profile_replaces_the_last_one() {
        let one = String::from_utf8(policy_profile(&set(), "A", "a")).unwrap();
        let two =
            String::from_utf8(policy_profile(&RuleSet::new(4, Vec::new()), "B", "b")).unwrap();
        for fixed in [
            PROFILE_IDENTIFIER,
            PROFILE_UUID,
            PAYLOAD_IDENTIFIER,
            PAYLOAD_UUID,
        ] {
            assert!(one.contains(fixed) && two.contains(fixed));
        }
    }

    #[test]
    fn names_are_escaped_and_control_characters_left_out() {
        let profile =
            String::from_utf8(policy_profile(&set(), "A & B <x>", "line\u{1}two")).unwrap();
        assert!(profile.contains("<string>A &amp; B &lt;x&gt;</string>"));
        assert!(profile.contains("<string>linetwo</string>"));
    }
}
