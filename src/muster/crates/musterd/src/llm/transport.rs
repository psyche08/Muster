//! Outbound identity and headers are built afresh for each candidate.
use super::{Error, Settings, credential, failed, invalid};
use muster_net::vnet::Vnet;
use muster_proto::v1::{LlmDeviceTarget, LlmGateway};
use reqwest::{Client, Method, RequestBuilder};
use std::{sync::Weak, time::Duration};

#[derive(Clone)]
pub(super) struct Link {
    vnet: Weak<Vnet>,
    target: LlmDeviceTarget,
    binding: (String, std::net::Ipv4Addr, std::net::Ipv4Addr),
}
impl Link {
    #[cfg(target_os = "macos")]
    fn resolve(vnet: &Weak<Vnet>, d: &LlmDeviceTarget) -> Result<Self, Error> {
        let binding = vnet
            .upgrade()
            .and_then(|v| v.model_link(&d.network, &d.device))
            .ok_or_else(failed)?;
        Ok(Self {
            vnet: vnet.clone(),
            target: d.clone(),
            binding,
        })
    }
    #[cfg(not(target_os = "macos"))]
    fn resolve(_: &Weak<Vnet>, _: &LlmDeviceTarget) -> Result<Self, Error> {
        Err(failed())
    }
    pub(super) async fn invalidated(&self) {
        while Self::resolve(&self.vnet, &self.target).is_ok_and(|v| v.binding == self.binding) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}
pub(super) fn available(vnet: &Weak<Vnet>, target: &LlmDeviceTarget) -> bool {
    Link::resolve(vnet, target).is_ok()
}
pub(super) async fn revoked(link: &Option<Link>) {
    match link {
        Some(link) => link.invalidated().await,
        None => std::future::pending().await,
    }
}

pub(super) fn request(
    settings: &Settings,
    g: &LlmGateway,
    vnet: &Weak<Vnet>,
    method: Method,
    path: &str,
) -> Result<(RequestBuilder, Option<Link>), Error> {
    if g.disabled || !g.adapter.is_empty() || super::retired(&g.base_url) {
        return Err(super::invalid());
    }
    let builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(300))
        .retry(reqwest::retry::never())
        .pool_max_idle_per_host(0);
    let (builder, root, link) = if let Some(d) = &g.device {
        #[cfg(target_os = "macos")]
        {
            let link = Link::resolve(vnet, d)?;
            let (interface, local, peer) = &link.binding;
            let client = builder
                .interface(interface)
                .local_address(std::net::IpAddr::V4(*local));
            (
                client,
                format!("http://{peer}:{}{}", d.port, d.prefix),
                Some(link),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (d, vnet);
            return Err(failed());
        }
    } else {
        (
            builder,
            g.base_url
                .strip_suffix("/v1")
                .unwrap_or(&g.base_url)
                .to_owned(),
            None,
        )
    };
    let client = crate::cloud_http::with_device_trust(builder)
        .and_then(|c| Ok(c.build()?))
        .map_err(|_| failed())?;
    let mut req = client.request(method, format!("{root}{path}"));
    if !g.keyless {
        let key = settings
            .keys
            .get(&g.id)
            .filter(|k| !k.is_empty())
            .ok_or_else(credential)?;
        if g.api_key_header {
            let mut value = reqwest::header::HeaderValue::from_str(key).map_err(|_| invalid())?;
            value.set_sensitive(true);
            req = req.header("x-api-key", value);
        } else {
            req = req.bearer_auth(key);
        }
    }
    if path.starts_with("/v1/messages") {
        req = req.header("anthropic-version", "2023-06-01");
    }
    Ok((req, link))
}
