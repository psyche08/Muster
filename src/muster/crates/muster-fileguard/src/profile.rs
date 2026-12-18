//! The file access policy as a configuration profile (ADR 0023).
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
//!
//! [`access_profile`] is the other half, for a Mac an MDM server manages
//! (ADR 0023): it allows the extension and grants it Full Disk Access, so
//! that delivered before Muster is installed, activating the extension asks
//! the user nothing. macOS refuses it from anywhere but an MDM server.

use crate::rules::RuleSet;

/// The extension's bundle identifier, which the access profile names.
pub const EXTENSION_IDENTIFIER: &str = "dev.linsheng.muster.fileguard";
/// The access profile's identifier.
pub const ACCESS_PROFILE_IDENTIFIER: &str = "dev.linsheng.muster.fileguard.access";
const ACCESS_PROFILE_UUID: &str = "0E3C7A52-2B1D-4F0B-9C5E-7D2A4E61B8C3";
const EXTENSIONS_PAYLOAD_IDENTIFIER: &str = "dev.linsheng.muster.fileguard.access.extensions";
const EXTENSIONS_PAYLOAD_UUID: &str = "5A8F2C1E-93B4-4D7A-8E26-1F0C9B3D7A45";
const PRIVACY_PAYLOAD_IDENTIFIER: &str = "dev.linsheng.muster.fileguard.access.privacy";
const PRIVACY_PAYLOAD_UUID: &str = "B7D41E09-6C2A-4F83-A15E-3E8F0D92C6B1";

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

/// The code requirement the access profile grants: the extension's
/// identifier, signed with a Developer ID certificate of `team`. The
/// extension's own designated requirement admits this signature, and
/// `check-fileguard.py` verifies every package against this text.
pub fn extension_requirement(team: &str) -> String {
    format!(
        "identifier \"{EXTENSION_IDENTIFIER}\" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] /* exists */ and certificate leaf[field.1.2.840.113635.100.6.1.13] /* exists */ and certificate leaf[subject.OU] = \"{team}\""
    )
}

/// A `.mobileconfig` for an MDM server (ADR 0023): a system extension
/// policy that allows the extension of `team`, keyed by its team ID, and a
/// privacy policy (PPPC) that grants it Full Disk Access by
/// [`extension_requirement`]. Delivered before Muster is installed, it
/// spares the approval in System Settings and the access dialog. A
/// profile installed by hand carrying these payloads is refused by
/// macOS, so the file is for the MDM server alone. None for a team that is
/// not ten letters and digits (an unsigned build has none).
pub fn access_profile(team: &str, name: &str, description: &str) -> Option<Vec<u8>> {
    if team.len() != 10
        || !team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return None;
    }
    Some(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>PayloadContent</key>
	<array>
		<dict>
			<key>AllowedSystemExtensions</key>
			<dict>
				<key>{team}</key>
				<array>
					<string>{extension}</string>
				</array>
			</dict>
			<key>PayloadDisplayName</key>
			<string>{name}</string>
			<key>PayloadIdentifier</key>
			<string>{extensions_identifier}</string>
			<key>PayloadType</key>
			<string>com.apple.system-extension-policy</string>
			<key>PayloadUUID</key>
			<string>{extensions_uuid}</string>
			<key>PayloadVersion</key>
			<integer>1</integer>
		</dict>
		<dict>
			<key>PayloadDisplayName</key>
			<string>{name}</string>
			<key>PayloadIdentifier</key>
			<string>{privacy_identifier}</string>
			<key>PayloadType</key>
			<string>com.apple.TCC.configuration-profile-policy</string>
			<key>PayloadUUID</key>
			<string>{privacy_uuid}</string>
			<key>PayloadVersion</key>
			<integer>1</integer>
			<key>Services</key>
			<dict>
				<key>SystemPolicyAllFiles</key>
				<array>
					<dict>
						<key>Authorization</key>
						<string>Allow</string>
						<key>CodeRequirement</key>
						<string>{requirement}</string>
						<key>Comment</key>
						<string>{name}</string>
						<key>Identifier</key>
						<string>{extension}</string>
						<key>IdentifierType</key>
						<string>bundleID</string>
						<key>StaticCode</key>
						<false/>
					</dict>
				</array>
			</dict>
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
            extension = EXTENSION_IDENTIFIER,
            requirement = escape(&extension_requirement(team)),
            name = escape(name),
            description = escape(description),
            extensions_identifier = EXTENSIONS_PAYLOAD_IDENTIFIER,
            extensions_uuid = EXTENSIONS_PAYLOAD_UUID,
            privacy_identifier = PRIVACY_PAYLOAD_IDENTIFIER,
            privacy_uuid = PRIVACY_PAYLOAD_UUID,
            identifier = ACCESS_PROFILE_IDENTIFIER,
            uuid = ACCESS_PROFILE_UUID,
        )
        .into_bytes(),
    )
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
    use crate::rules::{Mode, Operation, Others, Rule, Scope};

    fn set() -> RuleSet {
        RuleSet::new(
            3,
            vec![Rule {
                id: "r1".into(),
                path: "/Users/example/Contracts & <Drafts>".into(),
                scope: Scope::Subtree,
                operations: vec![Operation::Write, Operation::Delete],
                mode: Mode::Block,
                policy: String::new(),
                disabled: false,
                others: Others::Block,
                allowed: Vec::new(),
                allow_platform_binaries: false,
                refused: Vec::new(),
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

    #[test]
    fn the_access_profile_allows_and_grants_the_extension_of_the_team() {
        let profile =
            String::from_utf8(access_profile("ABCDE12345", "Access", "For MDM").unwrap()).unwrap();
        assert!(profile.contains("<string>com.apple.system-extension-policy</string>"));
        assert!(profile.contains("<string>com.apple.TCC.configuration-profile-policy</string>"));
        assert!(profile.contains("<key>SystemPolicyAllFiles</key>"));
        assert!(profile.contains(
            "<key>ABCDE12345</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>dev.linsheng.muster.fileguard</string>"
        ));
        // The requirement, escaped: quotes stay, nothing else needs it.
        assert!(profile.contains(&format!(
            "<string>{}</string>",
            extension_requirement("ABCDE12345")
        )));
        assert!(profile.contains(ACCESS_PROFILE_IDENTIFIER));
        // The policy travels in its own profile.
        assert!(!profile.contains("com.apple.ManagedClient.preferences"));
    }

    #[test]
    fn the_requirement_names_the_identifier_the_team_and_developer_id() {
        assert_eq!(
            extension_requirement("ABCDE12345"),
            "identifier \"dev.linsheng.muster.fileguard\" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] /* exists */ and certificate leaf[field.1.2.840.113635.100.6.1.13] /* exists */ and certificate leaf[subject.OU] = \"ABCDE12345\""
        );
    }

    #[test]
    fn no_access_profile_without_a_team() {
        for team in ["", "abcde12345", "ABCDE1234", "ABCDE12345X", "ABCDE-2345"] {
            assert!(access_profile(team, "A", "a").is_none(), "{team}");
        }
    }
}
