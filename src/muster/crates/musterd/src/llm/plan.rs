//! Validate the owner's immutable configuration before storing it and again
//! after decoding. No network lookups and no implicit cloud fallback.
use super::*;
use muster_llm::{route::Candidate, wire::Protocol};
use muster_proto::v1::{LlmGateway, LlmMember, LlmRoute};
use std::collections::HashSet;

pub(super) fn protocol(s: &str) -> Result<Protocol, Error> {
    match s {
        "chat" => Ok(Protocol::Chat),
        "messages" => Ok(Protocol::Messages),
        "responses" => Ok(Protocol::Responses),
        _ => Err(invalid()),
    }
}

pub(super) fn external(g: &LlmGateway) -> bool {
    if g.device.is_some() {
        return false;
    }
    !url::Url::parse(&g.base_url).is_ok_and(|u| match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    })
}

// This loopback hop can send data outside the host. Reserve the prefix
// independently of the adapter's port, including a trailing API version.
pub(super) fn bridge(g: &LlmGateway) -> bool {
    g.device.is_none()
        && url::Url::parse(&g.base_url).is_ok_and(|u| {
            u.host_str() == Some("127.0.0.1")
                && matches!(u.path(), "/muster-provider" | "/muster-provider/v1")
        })
}

pub(super) fn candidate(g: &LlmGateway, m: &LlmMember) -> Result<Candidate, Error> {
    Ok(Candidate {
        wire: protocol(&m.protocol)?,
        external: external(g) || bridge(g),
        tools: m.tools,
        images: m.images,
    })
}
pub(super) fn managed(c: &LlmConfig) -> bool {
    !c.routes.is_empty()
        || c.gateways.iter().any(|g| {
            g.device.is_some()
                || g.api_key_header
                || g.keyless
                || !g.adapter.is_empty()
                || g.disabled
        })
}

pub(super) fn normalize_provider(g: &mut LlmGateway) -> Result<(), Error> {
    if !g.adapter.is_empty() {
        if !g.base_url.is_empty()
            || g.device.is_some()
            || g.keyless
            || g.api_key_header
            || g.adapter.len() != 64
            || !g.adapter.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        return Ok(());
    }
    if let Some(d) = &mut g.device {
        if !g.base_url.is_empty()
            || g.keyless
            || d.port == 0
            || d.port > 65535
            || muster_core::DeviceId::from_hex(&d.device).is_err()
            || d.network.is_empty()
            || d.network.len() > 128
            || !d.network.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        d.prefix = d
            .prefix
            .trim()
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .to_owned();
        if !d.prefix.is_empty()
            && (!d.prefix.starts_with('/')
                || d.prefix.len() > 192
                || d.prefix[1..].split('/').any(|p| {
                    p.is_empty()
                        || !p
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                }))
        {
            return Err(invalid());
        }
    } else {
        if g.base_url.trim().is_empty() {
            return Err(invalid());
        }
        let ax = Config {
            base_url: g.base_url.trim().into(),
            ..Default::default()
        };
        g.base_url = ax.endpoint()?.as_str().trim_end_matches('/').into();
        if (g.keyless && (g.api_key_header || external(g)))
            || (bridge(g) && (g.keyless || g.api_key_header))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
pub(super) fn routes(
    c: &mut LlmConfig,
    ids: &mut HashSet<String>,
    names: &mut HashSet<String>,
) -> Result<(), Error> {
    if c.routes.len() > 32 {
        return Err(invalid());
    }
    for route in &mut c.routes {
        route.name = route.name.trim().into();
        if route.name.is_empty()
            || route.name.len() > 100
            || route.name.chars().any(char::is_control)
            || !names.insert(route.name.to_lowercase())
            || route.id.is_empty()
            || route.id.len() > 64
            || !route
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !ids.insert(route.id.clone())
            || route.members.is_empty()
            || route.members.len() > 16
            || route.first_content_seconds > 300
        {
            return Err(invalid());
        }
        if route.first_content_seconds == 0 {
            route.first_content_seconds = 120;
        }
        let mut seen = HashSet::new();
        for m in &mut route.members {
            let g = c
                .gateways
                .iter()
                .find(|g| g.id == m.gateway)
                .ok_or_else(invalid)?;
            let cap = candidate(g, m)?;
            m.model = muster_agent::ax_agent::checked_model(&m.model)?;
            if (route.codex || route.claude)
                && (!m.tools
                    || route.id.starts_with('-')
                    || route.codex && !matches!(m.protocol.as_str(), "chat" | "responses")
                    || route.claude && !matches!(m.protocol.as_str(), "chat" | "messages"))
                || m.model.is_empty()
                || !seen.insert((&m.gateway, &m.model))
                || cap.external && !route.allow_external
                || g.adapter.is_empty() && external(g) && !g.base_url.starts_with("https://")
            {
                return Err(invalid());
            }
        }
        if (c.asr_gateway == route.id || c.tts_gateway == route.id)
            || (c.translation_gateway == route.id
                && !route.members.iter().any(|m| m.protocol == "chat"))
            || (c.ax_gateway == route.id
                && !route
                    .members
                    .iter()
                    .any(|m| m.tools && matches!(m.protocol.as_str(), "chat" | "messages")))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
pub(super) fn selected<'a>(c: &'a LlmConfig, id: &str) -> Option<&'a LlmRoute> {
    c.routes.iter().find(|r| r.id == id)
}
