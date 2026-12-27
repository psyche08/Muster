//! The AX agent's rules (ADR 0024): which apps it may drive, what a
//! snapshot shows, which writes a node takes, how references and operation
//! ids work, and what the loopback gateway forwards. musterd applies them;
//! the platform adapter only reads and acts on elements it is told to.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use muster_proto::v1;
use serde::{Deserialize, Serialize};

use crate::display_text::Text;
use crate::native_key::Key;
use crate::{Error, display};

/// The API root when none is saved.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// Nodes a snapshot returns when the caller names no number, and at most.
pub const DEFAULT_NODES: usize = 2_000;
pub const MAX_NODES: usize = 4_000;
/// The longest a snapshot walks.
pub const SNAPSHOT_TIME: Duration = Duration::from_secs(5);
/// Characters kept of each string in a snapshot.
pub const MAX_TEXT: usize = 400;
/// The longest text one SET_VALUE writes.
pub const MAX_SET_TEXT: usize = 32_768;
/// Captures musterd keeps, one per app, and for how long.
pub const CAPTURES: usize = 8;
pub const CAPTURE_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a write waits for the owner to stop using the target app, and
/// how long that app's input must have been quiet.
pub const QUIET_WAIT: Duration = Duration::from_secs(3);
pub const QUIET_FOR: Duration = Duration::from_millis(500);
/// How long a gateway session token lives.
pub const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
/// Operation outcomes musterd remembers.
pub const OPS_KEPT: usize = 512;
/// Bundle ids on the owner's list.
pub const MAX_APPS: usize = 64;
const MAX_MODEL: usize = 200;
const MAX_BUNDLE_ID: usize = 255;

/// The role and subrole of secure text fields.
const SECURE: &str = "AXSecureTextField";

/// Apps the owner's list cannot admit: Muster itself, the system's
/// security and settings apps, terminals (arbitrary code), password
/// managers, and the provider apps Muster drives through their own
/// receipted controllers (SECURITY.md I7, I9). Prefixes end in a dot.
const DENIED: &[&str] = &[
    "dev.linsheng.",
    "com.apple.loginwindow",
    "com.apple.SecurityAgent",
    "com.apple.systempreferences",
    "com.apple.Settings",
    "com.apple.keychainaccess",
    "com.apple.Passwords",
    "com.apple.Terminal",
    "com.apple.ScriptEditor2",
    "com.apple.Automator",
    "com.apple.shortcuts",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "io.alacritty",
    "com.github.wez.wezterm",
    "co.zeit.hyper",
    "org.tabby",
    "com.raphaelamorim.rio",
    "dev.commandline.waveterm",
    "com.1password.",
    "com.agilebits.",
    "com.bitwarden.",
    "com.8bit.bitwarden",
    "com.dashlane.",
    "com.lastpass.",
    "com.nordpass.",
    "com.nordsec.nordpass",
    "me.proton.pass.",
];

/// How the gateway sends the real key upstream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Auth {
    /// Anthropic's `x-api-key` header.
    #[default]
    #[serde(rename = "x-api-key")]
    ApiKey,
    /// `Authorization: Bearer`.
    #[serde(rename = "bearer")]
    Bearer,
}

impl Auth {
    pub fn name(self) -> &'static str {
        match self {
            Self::ApiKey => "x-api-key",
            Self::Bearer => "bearer",
        }
    }

    pub fn parse(name: &str) -> Result<Auth, Error> {
        match name.trim() {
            "" | "x-api-key" => Ok(Self::ApiKey),
            "bearer" => Ok(Self::Bearer),
            other => Err(Error::Invalid(display!(ax::BAD_AUTH, auth = other))),
        }
    }

    /// The header that carries `key` upstream.
    pub fn header(self, key: &str) -> (&'static str, String) {
        match self {
            Self::ApiKey => ("x-api-key", key.to_owned()),
            Self::Bearer => ("authorization", format!("Bearer {key}")),
        }
    }
}

/// The non-secret configuration, as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Empty means [`DEFAULT_BASE_URL`].
    pub base_url: String,
    /// Empty means the Agent SDK's default model.
    pub model: String,
    pub auth: Auth,
    /// The bundle ids the owner chose.
    pub apps: Vec<String>,
    /// Legacy records with a populated list keep their restriction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowlist_enabled: Option<bool>,
    /// Explicit local opt-in for bounded native recovery screenshots.
    pub recovery_images: bool,
}

impl Config {
    /// The API root in use. A root saved with its `/v1`, before SAVE took
    /// it off, reads without it (see [`without_v1`]).
    pub fn base_url(&self) -> Cow<'_, str> {
        if self.base_url.is_empty() {
            Cow::Borrowed(DEFAULT_BASE_URL)
        } else {
            without_v1(&self.base_url)
        }
    }

    /// The checked API root.
    pub fn endpoint(&self) -> Result<url::Url, Error> {
        crate::owner_endpoint::checked_base_url(&self.base_url())
            .map_err(|why| Error::Invalid(display!(ax::BAD_BASE_URL, why = why)))
    }

    /// This configuration with a SAVE request's fields applied. SAVE sets
    /// only the endpoint, model and auth it carries: an absent field keeps
    /// its value, so a client never writes back one it read before another
    /// client changed it. The app list changes only through
    /// [`Config::allowed`] and [`Config::removed`], so a client holding an
    /// old list cannot write it back. A root entered with its `/v1` is
    /// stored without it.
    pub fn saved(&self, r: &v1::AxAgentRequest) -> Result<Config, Error> {
        let base_url = match r.base_url.as_deref().map(|base| without_v1(base.trim())) {
            Some(base_url) if base_url == DEFAULT_BASE_URL => String::new(),
            Some(base_url) => base_url.into_owned(),
            None => self.base_url.clone(),
        };
        let next = Config {
            base_url,
            model: match &r.model {
                Some(model) => checked_model(model)?,
                None => self.model.clone(),
            },
            auth: match &r.auth {
                Some(auth) => Auth::parse(auth)?,
                None => self.auth,
            },
            apps: self.apps.clone(),
            allowlist_enabled: self.allowlist_enabled,
            recovery_images: self.recovery_images,
        };
        next.endpoint()?;
        Ok(next)
    }

    /// This configuration with `apps` added to the list, in order.
    pub fn allowed(&self, apps: &[String]) -> Result<Config, Error> {
        let mut list = self.apps.clone();
        list.extend(apps.iter().cloned());
        Ok(Config {
            apps: checked_apps(&list)?,
            allowlist_enabled: Some(self.restricted()),
            ..self.clone()
        })
    }

    /// This configuration with `apps` taken off the list. A bundle id that
    /// is not on it is ignored.
    pub fn removed(&self, apps: &[String]) -> Result<Config, Error> {
        let gone = checked_apps(apps)?;
        Ok(Config {
            allowlist_enabled: Some(self.restricted()),
            apps: self
                .apps
                .iter()
                .filter(|app| !gone.contains(app))
                .cloned()
                .collect(),
            ..self.clone()
        })
    }

    /// Whether `next` sends requests to another API root. A stored key
    /// stays with the endpoint it was saved for: a SAVE that moves the
    /// endpoint must carry a new key when one is stored, so a key never
    /// reaches a host the owner did not save it for. The roots are
    /// compared as the gateway uses them (parsed, without a trailing
    /// slash or a final `/v1`), so another spelling of the same root is
    /// no move.
    pub fn moves_endpoint(&self, next: &Config) -> bool {
        self.root() != next.root()
    }

    fn root(&self) -> String {
        self.endpoint().map_or_else(
            |_| self.base_url().into_owned(),
            |url| url.as_str().trim_end_matches('/').to_owned(),
        )
    }

    /// Whether gateway sessions opened under `self` must end once `next`
    /// is saved: they carry the endpoint, auth and key they began with.
    pub fn moves_sessions(&self, next: &Config, new_key: bool) -> bool {
        new_key || self.moves_endpoint(next) || self.auth != next.auth
    }

    /// The status a client shows; `message` is the last result.
    pub fn status(
        &self,
        supported: bool,
        key_stored: bool,
        message: Option<Text>,
    ) -> v1::AxAgentStatus {
        let (message, message_text) = message.map(Text::split).unwrap_or_default();
        v1::AxAgentStatus {
            supported,
            base_url: self.base_url().into_owned(),
            model: self.model.clone(),
            auth: self.auth.name().to_owned(),
            key_stored,
            recovery_images: Some(self.recovery_images),
            allowlist_enabled: Some(self.restricted()),
            apps: self.apps.clone(),
            message,
            message_text,
            ..Default::default()
        }
    }

    pub fn restricted(&self) -> bool {
        self.allowlist_enabled.unwrap_or(!self.apps.is_empty())
    }

    /// Whether `bundle` may be driven; why not otherwise.
    pub fn admit(&self, bundle: &str) -> Result<(), Error> {
        if denied(bundle) {
            return Err(Error::Unavailable(display!(ax::DENIED, app = bundle)));
        }
        if self.restricted() && !self.apps.iter().any(|app| app == bundle) {
            return Err(Error::Unavailable(display!(ax::NOT_LISTED, app = bundle)));
        }
        Ok(())
    }
}

/// `base` without the `/v1` that ends its path. The gateway puts `/v1/…`
/// under the API root itself, so a root entered with its `/v1`, as
/// OpenAI-style settings and many gateways write it, would send every
/// request to `/v1/v1/…`, which answers 404. Repeated, so the result is a
/// fixed point. Every other path, and what is not a URL, stays as it is
/// for [`crate::owner_endpoint::checked_base_url`] to judge.
fn without_v1(base: &str) -> Cow<'_, str> {
    let Ok(mut url) = url::Url::parse(base) else {
        return Cow::Borrowed(base);
    };
    let mut root = url.path().trim_end_matches('/');
    if !root.ends_with("/v1") {
        return Cow::Borrowed(base);
    }
    while let Some(rest) = root.strip_suffix("/v1") {
        root = rest.trim_end_matches('/');
    }
    let root = root.to_owned();
    url.set_path(&root);
    Cow::Owned(url.as_str().trim_end_matches('/').to_owned())
}

/// The local gateways the AX agent can use (ADR 0024 §5), preferred
/// first: CatBoss, the company build of Magpie, before Magpie. Each writes
/// `~/.config/<name>/gateway.json` while it serves.
pub const GATEWAYS: &[(&str, &str)] = &[("catboss", "CatBoss"), ("magpie", "Magpie")];

/// The key a gateway fill stores. CatBoss and Magpie take any key while
/// they hold no gateway keys of their own; one that holds some refuses it,
/// and the owner enters one of its keys instead.
pub const GATEWAY_KEY: &str = "muster-ax-agent";

/// The longest `gateway.json` read.
const MAX_GATEWAY_FILE: u64 = 64 * 1024;

/// What a gateway's `gateway.json` says; the rest of it is ignored.
#[derive(Deserialize)]
struct GatewayFile {
    addr: String,
    #[serde(default)]
    pid: u32,
}

/// The product name of the gateway called `name`.
pub fn gateway_label(name: &str) -> Option<&'static str> {
    GATEWAYS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, label)| *label)
}

/// The API root a gateway's `gateway.json` names, when the process that
/// wrote it is alive and it listens where this Mac reaches it over
/// loopback: a loopback address, or every address (then 127.0.0.1 or
/// ::1). A gateway on a LAN address only is left out: an owner endpoint
/// takes HTTP only to loopback. A file left behind by a gateway that quit
/// names a process that is gone.
pub fn gateway_root(file: &[u8], alive: impl FnOnce(u32) -> bool) -> Option<String> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    let file: GatewayFile = serde_json::from_slice(file).ok()?;
    let addr: SocketAddr = file.addr.trim().parse().ok()?;
    if addr.port() == 0 || file.pid == 0 {
        return None;
    }
    let ip = match addr.ip() {
        ip if ip.is_loopback() => ip,
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        _ => return None,
    };
    if !alive(file.pid) {
        return None;
    }
    let root = format!("http://{}", SocketAddr::new(ip, addr.port()));
    crate::owner_endpoint::checked_base_url(&root).ok()?;
    Some(root)
}

/// The gateways running under `config_dir` (the owner's `~/.config`),
/// preferred first.
pub fn local_gateways(
    config_dir: &std::path::Path,
    alive: impl Fn(u32) -> bool,
) -> Vec<v1::AxAgentGateway> {
    GATEWAYS
        .iter()
        .filter_map(|&(name, label)| {
            let file = read_gateway_file(&config_dir.join(name).join("gateway.json"))?;
            Some(v1::AxAgentGateway {
                name: name.into(),
                label: label.into(),
                base_url: gateway_root(&file, &alive)?,
            })
        })
        .collect()
}

/// A regular file of at most [`MAX_GATEWAY_FILE`] bytes. Anything else, a
/// pipe whose open would wait for a writer included, is no gateway.
fn read_gateway_file(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_GATEWAY_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_GATEWAY_FILE).then_some(bytes)
}

/// A model name, or empty for the SDK's default.
pub fn checked_model(model: &str) -> Result<String, Error> {
    let model = model.trim();
    let valid = model.len() <= MAX_MODEL
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:/@[]".contains(c));
    if valid {
        Ok(model.to_owned())
    } else {
        Err(Error::Invalid(display!(ax::BAD_MODEL)))
    }
}

/// A reverse-DNS bundle id: letters, digits, `.`, `-` and `_`, with a dot
/// inside. It goes into a code requirement, so nothing else is allowed.
pub fn checked_bundle_id(bundle: &str) -> Result<String, Error> {
    let bundle = bundle.trim();
    let valid = !bundle.is_empty()
        && bundle.len() <= MAX_BUNDLE_ID
        && bundle.contains('.')
        && !bundle.starts_with('.')
        && !bundle.ends_with('.')
        && bundle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if valid {
        Ok(bundle.to_owned())
    } else {
        Err(Error::Invalid(display!(ax::BAD_BUNDLE_ID, app = bundle)))
    }
}

fn checked_apps(apps: &[String]) -> Result<Vec<String>, Error> {
    let mut list: Vec<String> = Vec::new();
    for app in apps {
        let app = checked_bundle_id(app)?;
        if !list.contains(&app) {
            list.push(app);
        }
    }
    if list.len() > MAX_APPS {
        return Err(Error::Invalid(display!(
            ax::TOO_MANY_APPS,
            limit = MAX_APPS
        )));
    }
    Ok(list)
}

/// Whether the owner's list can never admit `bundle`.
pub fn denied(bundle: &str) -> bool {
    let provider = muster_core::apps::APPS
        .iter()
        .any(|app| app.bundle_id.eq_ignore_ascii_case(bundle));
    provider
        || DENIED.iter().any(|denied| match denied.strip_suffix('.') {
            Some(prefix) => {
                // Bytes, not a str slice: a bundle id from the OS need not
                // be ASCII, and a slice inside a character would panic.
                let bytes = bundle.as_bytes();
                bytes.len() > denied.len()
                    && bytes[..denied.len()].eq_ignore_ascii_case(denied.as_bytes())
                    || bundle.eq_ignore_ascii_case(prefix)
            }
            None => bundle.eq_ignore_ascii_case(denied),
        })
}

/// The code requirement a process of `bundle` must satisfy: its own
/// identifier, signed by Apple or by a developer Apple issued an identity
/// to. Ad-hoc and unsigned code fails it. `bundle` must have passed
/// [`checked_bundle_id`].
pub fn requirement(bundle: &str) -> String {
    format!("identifier \"{bundle}\" and (anchor apple or anchor apple generic)")
}

/// An element in one capture: `c<capture>.<index>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ref {
    pub capture: u64,
    pub index: u32,
}

impl Ref {
    pub fn parse(text: &str) -> Result<Ref, Error> {
        let bad = || Error::Invalid(display!(ax::BAD_REF, reference = text));
        let (capture, index) = text
            .trim()
            .strip_prefix('c')
            .and_then(|rest| rest.split_once('.'))
            .ok_or_else(bad)?;
        let digits =
            |s: &str| !s.is_empty() && s.len() <= 19 && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(capture) || !digits(index) {
            return Err(bad());
        }
        Ok(Ref {
            capture: capture.parse().map_err(|_| bad())?,
            index: index.parse().map_err(|_| bad())?,
        })
    }
}

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "c{}.{}", self.capture, self.index)
    }
}

pub fn capture_name(capture: u64) -> String {
    format!("c{capture}")
}

/// One element as the platform read it, in walk order (parents first).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub depth: u32,
    pub role: String,
    pub subrole: String,
    pub title: String,
    pub description: String,
    pub value: String,
    pub identifier: String,
    pub placeholder: String,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub actions: Vec<String>,
    pub value_settable: bool,
}

impl Node {
    /// Secure text itself; see [`secure_flags`] for its descendants.
    pub fn is_secure(&self) -> bool {
        self.role == SECURE || self.subrole == SECURE
    }

    /// What must still match when a write re-reads the element: its role,
    /// subrole and identifier, or its title when it has no identifier.
    pub fn fingerprint(&self) -> String {
        let name = if self.identifier.is_empty() {
            &self.title
        } else {
            &self.identifier
        };
        format!("{}\u{1f}{}\u{1f}{}", self.role, self.subrole, name)
    }
}

/// Which nodes are secure text or inside it, from walk order and depth.
pub fn secure_flags(nodes: &[Node]) -> Vec<bool> {
    let mut flags = Vec::with_capacity(nodes.len());
    // The depth of the secure node the walk is inside, if any.
    let mut inside: Option<u32> = None;
    for node in nodes {
        if inside.is_some_and(|depth| node.depth <= depth) {
            inside = None;
        }
        let secure = inside.is_some() || node.is_secure();
        if secure && inside.is_none() {
            inside = Some(node.depth);
        }
        flags.push(secure);
    }
    flags
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The nodes of capture `capture` as a client sees them: strings clipped,
/// secure values withheld.
pub fn project(capture: u64, nodes: &[Node]) -> Vec<v1::AxNode> {
    let secure = secure_flags(nodes);
    nodes
        .iter()
        .zip(secure)
        .enumerate()
        .map(|(index, (node, secure))| v1::AxNode {
            r#ref: Ref {
                capture,
                index: index as u32,
            }
            .to_string(),
            depth: node.depth,
            role: clip(&node.role),
            subrole: clip(&node.subrole),
            title: clip(&node.title),
            description: clip(&node.description),
            value: if secure {
                String::new()
            } else {
                clip(&node.value)
            },
            identifier: clip(&node.identifier),
            placeholder: clip(&node.placeholder),
            enabled: node.enabled,
            focused: node.focused,
            selected: node.selected,
            actions: node.actions.iter().take(16).map(|a| clip(a)).collect(),
            secure,
            value_settable: node.value_settable && !secure,
        })
        .collect()
}

/// A write the agent asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Press,
    Focus,
    SetValue(String),
    Key(Key),
}

impl Act {
    /// The write an AX request asks for; `None` for APPS and SNAPSHOT.
    pub fn of(r: &v1::AxRequest) -> Result<Option<Act>, Error> {
        use v1::ax_request::Verb;
        let verb = Verb::try_from(r.verb).map_err(|_| {
            // i18n: diagnostic detail for a malformed local request
            Error::Invalid("unknown AX verb".into())
        })?;
        Ok(Some(match verb {
            Verb::Apps | Verb::Snapshot => return Ok(None),
            Verb::Press => Act::Press,
            Verb::Focus => Act::Focus,
            Verb::SetValue => {
                let length = r.text.chars().count();
                if length > MAX_SET_TEXT {
                    return Err(Error::Invalid(display!(
                        ax::TEXT_TOO_LONG,
                        length = length,
                        limit = MAX_SET_TEXT
                    )));
                }
                Act::SetValue(r.text.clone())
            }
            Verb::Key => Act::Key(
                Key::parse(&r.key)
                    .ok_or_else(|| Error::Invalid(display!(ax::UNKNOWN_KEY, key = r.key)))?,
            ),
        }))
    }

    /// What a repeated op id must match: the verb, reference and payload.
    pub fn body(&self, reference: Ref) -> String {
        match self {
            Act::Press => format!("press {reference}"),
            Act::Focus => format!("focus {reference}"),
            Act::SetValue(text) => format!("set {reference} {text}"),
            Act::Key(key) => format!("key {reference} {}", key.name()),
        }
    }

    /// Whether `node`, as re-read just before acting, takes this write.
    /// `secure` is the node's flag from [`secure_flags`]; whether a key's
    /// target is still focused is re-read by the platform.
    pub fn check(&self, reference: Ref, node: &Node, secure: bool) -> Result<(), Error> {
        let refuse = |text: Text| Err(Error::Conflict(text));
        let reference = reference.to_string();
        if secure && !matches!(self, Act::Press) {
            return refuse(display!(ax::SECURE, reference = reference));
        }
        if !node.enabled {
            return refuse(display!(ax::DISABLED, reference = reference));
        }
        match self {
            Act::Press if !node.actions.iter().any(|a| a == "AXPress") => {
                refuse(display!(ax::NOT_PRESSABLE, reference = reference))
            }
            Act::SetValue(_) if !node.value_settable => {
                refuse(display!(ax::NOT_SETTABLE, reference = reference))
            }
            _ => Ok(()),
        }
    }
}

/// A running app with a user interface, as the OS lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningApp {
    pub pid: u32,
    pub bundle_id: String,
    pub name: String,
    pub frontmost: bool,
}

/// An element the platform can act on again; only the adapter that made
/// it looks inside.
pub type Handle = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// One read of an app's window: its nodes in walk order, the handles of
/// the same elements, and whether the walk finished.
pub struct Capture {
    pub window: String,
    pub nodes: Vec<Node>,
    pub handles: Vec<Handle>,
    pub complete: bool,
}

/// What a write did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Acted {
    /// Done; for SET_VALUE, the value read back.
    Applied { value: Option<String> },
    /// Refused before anything reached the app.
    NotDone(String),
    /// It may or may not have reached the app.
    Unknown(String),
}

/// What a key the platform sent did. A key posted through the
/// Accessibility call returns success with no sign of delivery, and
/// macOS 27.3 delivered none to an AppKit window behind the frontmost app
/// (ADR 0006): unless `frontmost`, its outcome is unknown, and the agent
/// reads the app again instead of assuming it landed.
pub fn key_sent(route: crate::native_key::Route, frontmost: bool) -> Acted {
    match route {
        crate::native_key::Route::Process => Acted::Applied { value: None },
        crate::native_key::Route::Accessibility if frontmost => Acted::Applied { value: None },
        crate::native_key::Route::Accessibility => Acted::Unknown(
            // i18n: diagnostic detail inside an operation error
            "the key went through the Accessibility call, which an app in the background may not receive".into(),
        ),
    }
}

/// What only the operating system can do for the AX agent: list apps,
/// check a signature, read a window and act on one element. It decides
/// nothing; musterd applies this module's rules around every call.
/// Blocking: call it off the async runtime.
pub trait Os: Send + Sync {
    /// Apps with a user interface.
    fn apps(&self) -> Vec<RunningApp>;
    /// Whether `pid` satisfies the code `requirement`.
    fn signed(&self, pid: u32, requirement: &str) -> bool;
    /// Whether this process may read and act on other apps.
    fn trusted(&self) -> bool;
    /// The focused window of `pid` (else its main, else its first), at
    /// most `max_nodes` nodes within `budget`. Never raises or activates.
    fn capture(&self, pid: u32, max_nodes: usize, budget: Duration) -> Result<Capture, String>;
    /// The element read again, for the checks just before a write.
    fn read(&self, element: &Handle) -> Result<Node, String>;
    /// Whether `element` is the focused element of `pid` now.
    fn focused(&self, pid: u32, element: &Handle) -> bool;
    /// One write on `element` of `pid`, in the background.
    fn act(&self, pid: u32, element: &Handle, act: &Act) -> Acted;
    /// A generation of the local input that could reach `pid`; it changes
    /// only when such input happened.
    fn input_generation(&self, pid: u32) -> u64;
    /// Keep attributing input to `pid` for `period`, so a generation read
    /// now still compares exactly that long after: past the platform's
    /// usual watch, input anywhere would count as reaching `pid`.
    fn watch_input(&self, pid: u32, period: Duration);
    /// How long input that could reach `pid` has been quiet.
    fn input_idle(&self, pid: u32) -> Duration;
    /// The frontmost app's pid.
    fn frontmost(&self) -> Option<u32>;
    /// Which code this is. Its handles mean nothing to another backend.
    fn backend(&self) -> Backend {
        Backend::Native
    }
    /// What someone checking the backend should know, such as snapshots it
    /// could not make itself.
    fn backend_note(&self) -> Option<String> {
        None
    }
}

/// The code that reads and acts on elements behind [`Os`] (ADR 0024 §4).
/// Both obey the same rules: musterd applies them around every call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    /// Muster's own Accessibility calls.
    Native,
    /// Cua Driver's Rust code, in this process.
    Cua,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Cua => "cua",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Native, Self::Cua]
            .into_iter()
            .find(|b| b.name() == text.trim())
    }
}

/// The local owner's switch: `muster debug ax-backend`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendSetting {
    /// This build's choice (see [`BackendSetting::backend`]).
    #[default]
    Auto,
    Native,
    Cua,
}

impl BackendSetting {
    const ALL: [Self; 3] = [Self::Auto, Self::Native, Self::Cua];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Native => "native",
            Self::Cua => "cua",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == text.trim())
    }

    /// The backend requests use now. A write to an element another backend
    /// read is refused as stale.
    pub fn backend(self) -> Backend {
        match self {
            Self::Auto | Self::Cua => Backend::Cua,
            Self::Native => Backend::Native,
        }
    }

    /// `muster debug ax-backend status`: the setting, and what `os`, the
    /// adapter it picked, is and says.
    pub fn describe(self, os: Option<&dyn Os>) -> String {
        let name = self.name();
        let Some(os) = os else {
            // i18n: command-line diagnostic
            return format!("{name}: this platform has no AX agent (ADR 0024)");
        };
        let used = os.backend().name();
        // i18n: command-line diagnostic
        let line = format!("{name}: the AX agent uses the {used} backend (ADR 0024)");
        match os.backend_note() {
            Some(note) => format!("{line}; {note}"),
            None => line,
        }
    }
}

/// What a repeated op id gets.
#[derive(Clone, Debug, PartialEq)]
pub enum Begin {
    /// First use: act, then [`Ops::finish`].
    Fresh,
    /// Seen with the same body: its recorded outcome, marked repeated.
    Repeat(v1::AxOutcome),
    /// Seen with another body: refused.
    Different,
}

/// Recent operation outcomes, so an op id acts at most once (SECURITY.md
/// I4). An op starts as UNKNOWN and keeps that outcome if it never
/// finishes, so a concurrent or later repeat never acts again.
#[derive(Default)]
pub struct Ops {
    entries: HashMap<String, (String, v1::AxOutcome)>,
    order: VecDeque<String>,
}

impl Ops {
    /// What `op_id` already recorded, without recording anything: a repeat
    /// is answered before any check that could refuse it (I4).
    pub fn recorded(&self, op_id: &str, body: &str) -> Option<Begin> {
        let (seen, outcome) = self.entries.get(op_id)?;
        if seen != body {
            return Some(Begin::Different);
        }
        let mut outcome = outcome.clone();
        outcome.repeated = true;
        Some(Begin::Repeat(outcome))
    }

    pub fn begin(&mut self, op_id: &str, body: &str) -> Begin {
        if let Some(recorded) = self.recorded(op_id, body) {
            return recorded;
        }
        if self.order.len() >= OPS_KEPT
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(op_id.to_owned());
        let (message, message_text) = display!(ax::OP_PENDING, op = op_id).split();
        self.entries.insert(
            op_id.to_owned(),
            (
                body.to_owned(),
                v1::AxOutcome {
                    status: v1::ax_outcome::Status::Unknown as i32,
                    op_id: op_id.to_owned(),
                    message,
                    message_text,
                    ..Default::default()
                },
            ),
        );
        Begin::Fresh
    }

    pub fn finish(&mut self, op_id: &str, outcome: &v1::AxOutcome) {
        if let Some((_, recorded)) = self.entries.get_mut(op_id) {
            *recorded = outcome.clone();
        }
    }
}

/// An outcome with its message.
pub fn outcome(status: v1::ax_outcome::Status, op_id: &str, message: Text) -> v1::AxOutcome {
    let (message, message_text) = message.split();
    v1::AxOutcome {
        status: status as i32,
        op_id: op_id.to_owned(),
        message,
        message_text,
        ..Default::default()
    }
}

/// Whether the gateway forwards a request for `path`: the versioned API
/// only, in plain path characters, with no segment that starts with a dot.
/// A backslash, a percent escape, a `;` or any other byte is refused: URL
/// parsers and upstream servers treat some of them as separators or path
/// parameters (`..;`) and resolve the dots after this check. The API's own
/// paths need none of them.
pub fn gateway_path_allowed(path: &str) -> bool {
    path.starts_with("/v1/")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~/:@!$&'()*+,=".contains(&b))
        && !path.split('/').any(|segment| segment.starts_with('.'))
}

/// Request or response headers the gateway never copies: hop-by-hop
/// headers, the caller's own credentials and cookies, and lengths the HTTP
/// stack recomputes.
pub fn gateway_drops_header(name: &str) -> bool {
    const DROPPED: &[&str] = &[
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "host",
        "content-length",
        "authorization",
        "x-api-key",
        "cookie",
        "set-cookie",
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
    ];
    DROPPED.iter().any(|d| d.eq_ignore_ascii_case(name))
}

/// The upstream URL for `path_and_query` under the API root `base`, once
/// parsed: `None` unless it stays on `base`'s scheme, host and port and
/// under `{base path}/v1/`.
pub fn gateway_upstream(base: &url::Url, path_and_query: &str) -> Option<url::Url> {
    let root = base.as_str().trim_end_matches('/');
    let url = url::Url::parse(&format!("{root}{path_and_query}")).ok()?;
    let under = format!("{}/v1/", base.path().trim_end_matches('/'));
    let same_origin = url.scheme() == base.scheme()
        && url.host_str() == base.host_str()
        && url.port_or_known_default() == base.port_or_known_default();
    (same_origin
        && url.path().starts_with(&under)
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// The session token a gateway request carries, from `x-api-key` or a
/// bearer `authorization` header.
pub fn gateway_token<'a>(
    x_api_key: Option<&'a str>,
    authorization: Option<&'a str>,
) -> Option<&'a str> {
    x_api_key.or_else(|| {
        authorization.and_then(|value| {
            value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
        })
    })
}

/// Compares a presented token with a live one in constant time.
pub fn token_matches(given: &str, live: &str) -> bool {
    let (given, live) = (given.as_bytes(), live.as_bytes());
    if given.len() != live.len() {
        return false;
    }
    given
        .iter()
        .zip(live)
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backend_setting_reads_back_what_it_writes() {
        for setting in BackendSetting::ALL {
            assert_eq!(BackendSetting::parse(setting.name()), Some(setting));
        }
        assert_eq!(BackendSetting::parse(" cua\n"), Some(BackendSetting::Cua));
        for unknown in ["", "CUA", "swift", "cua native"] {
            assert_eq!(BackendSetting::parse(unknown), None, "{unknown:?}");
        }
        assert_eq!(BackendSetting::default(), BackendSetting::Auto);
        assert_eq!(BackendSetting::Native.backend(), Backend::Native);
        assert_eq!(BackendSetting::Cua.backend(), Backend::Cua);
        for backend in [Backend::Native, Backend::Cua] {
            assert_eq!(Backend::parse(backend.name()), Some(backend));
        }
        assert_eq!(Backend::parse("auto"), None);
    }

    #[test]
    fn a_gateway_is_reached_over_loopback_while_its_process_lives() {
        let file = |addr: &str| format!(r#"{{"addr":"{addr}","pid":42,"serves":"app"}}"#);
        let alive = |pid| pid == 42;
        let root = |addr: &str| gateway_root(file(addr).as_bytes(), alive);
        assert_eq!(
            root("127.0.0.1:3425").as_deref(),
            Some("http://127.0.0.1:3425")
        );
        assert_eq!(root("[::1]:3425").as_deref(), Some("http://[::1]:3425"));
        // Listening everywhere (`catboss lan on`): reached on loopback.
        assert_eq!(
            root("0.0.0.0:3425").as_deref(),
            Some("http://127.0.0.1:3425")
        );
        assert_eq!(root("[::]:3425").as_deref(), Some("http://[::1]:3425"));
        // Only a LAN address: plain HTTP would leave this Mac.
        assert_eq!(root("192.168.1.20:3425"), None);
        assert_eq!(root("127.0.0.1:0"), None);
        assert_eq!(root("localhost:3425"), None);
        // A file left behind by a gateway that quit.
        assert_eq!(
            gateway_root(file("127.0.0.1:3425").as_bytes(), |_| false),
            None
        );
        assert_eq!(
            gateway_root(br#"{"addr":"127.0.0.1:3425"}"#, |_| true),
            None
        );
        assert_eq!(gateway_root(b"not json", |_| true), None);
    }

    #[test]
    fn catboss_is_preferred_and_odd_files_are_no_gateway() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, body: &[u8]| {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
            std::fs::write(dir.path().join(name).join("gateway.json"), body).unwrap();
        };
        assert!(local_gateways(dir.path(), |_| true).is_empty());
        write("magpie", br#"{"addr":"127.0.0.1:4000","pid":7}"#);
        write("catboss", br#"{"addr":"127.0.0.1:3425","pid":7}"#);
        let found = local_gateways(dir.path(), |_| true);
        let names: Vec<_> = found
            .iter()
            .map(|g| (g.name.as_str(), g.label.as_str(), g.base_url.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("catboss", "CatBoss", "http://127.0.0.1:3425"),
                ("magpie", "Magpie", "http://127.0.0.1:4000"),
            ]
        );
        // Too long to be a gateway's own file.
        let mut long = br#"{"addr":"127.0.0.1:3425","pid":7,"pad":""#.to_vec();
        long.extend(std::iter::repeat_n(b'x', 70 * 1024));
        long.extend(br#""}"#);
        write("catboss", &long);
        assert_eq!(local_gateways(dir.path(), |_| true).len(), 1);
        // A directory where the file should be.
        std::fs::remove_file(dir.path().join("magpie/gateway.json")).unwrap();
        std::fs::create_dir(dir.path().join("magpie/gateway.json")).unwrap();
        assert!(local_gateways(dir.path(), |_| true).is_empty());
        assert_eq!(gateway_label("catboss"), Some("CatBoss"));
        assert_eq!(gateway_label("other"), None);
    }

    fn node(depth: u32, role: &str) -> Node {
        Node {
            depth,
            role: role.into(),
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn list_mode_is_independent_of_edits_and_never_bypasses_fixed_denials() {
        let app = "com.example.Editor";
        let mut c = Config::default();
        assert_eq!(c.status(true, false, None).allowlist_enabled, Some(false));
        assert!(c.admit(app).is_ok());
        assert!(c.admit("com.apple.Terminal").is_err());
        c = c.allowed(&[app.into()]).unwrap();
        assert!(!c.restricted());
        c.allowlist_enabled = Some(true);
        assert!(c.admit(app).is_ok());
        let empty = c.removed(&[app.into()]).unwrap();
        assert!(empty.admit(app).is_err());
        let old: Config = serde_json::from_str(r#"{"apps":["com.example.Editor"]}"#).unwrap();
        assert!(old.restricted());
        assert!(old.removed(&[app.into()]).unwrap().restricted());
    }

    #[test]
    fn the_owners_list_admits_only_what_the_deny_list_allows() {
        let config = Config {
            apps: vec!["com.apple.TextEdit".into(), "com.apple.Terminal".into()],
            ..Default::default()
        };
        assert!(config.admit("com.apple.TextEdit").is_ok());
        assert!(matches!(
            config.admit("com.apple.Terminal"),
            Err(Error::Unavailable(_))
        ));
        assert!(matches!(
            config.admit("com.apple.Notes"),
            Err(Error::Unavailable(_))
        ));
        for bundle in [
            "dev.linsheng.muster",
            "dev.linsheng.musterd",
            "com.1password.1password",
            "com.anthropic.claudefordesktop",
            "com.openai.codex",
            "com.stablyai.orca",
            "com.apple.systempreferences",
            "com.apple.loginwindow",
            "COM.APPLE.TERMINAL",
            // Every password manager Orca's computer use blocks.
            "com.1password.safari",
            "com.bitwarden.desktop",
            "com.dashlane.dashlanephonefinal",
            "com.lastpass.LastPass",
            "com.nordsec.nordpass",
            "me.proton.pass.electron",
            "me.proton.pass.catalyst",
        ] {
            assert!(denied(bundle), "{bundle}");
        }
        for bundle in [
            "com.apple.TextEdit",
            "dev.linshengx.tool",
            "com.dashlanex.app",
            // Not ASCII, with a character across a prefix's length.
            "com.例子.app",
            "dev.wa例p.x",
        ] {
            assert!(!denied(bundle), "{bundle}");
        }
    }

    #[test]
    fn bundle_ids_cannot_escape_the_code_requirement() {
        assert!(checked_bundle_id("com.apple.TextEdit").is_ok());
        for bad in [
            "",
            "TextEdit",
            "com.apple.TextEdit\" or anchor trusted",
            "com apple",
            ".com.x",
            "com.x.",
        ] {
            assert!(checked_bundle_id(bad).is_err(), "{bad}");
        }
        assert_eq!(
            requirement("com.apple.TextEdit"),
            "identifier \"com.apple.TextEdit\" and (anchor apple or anchor apple generic)"
        );
    }

    #[test]
    fn save_checks_every_field_and_never_touches_the_list() {
        let config = Config {
            apps: vec!["com.apple.TextEdit".into()],
            ..Default::default()
        };
        let saved = config
            .saved(&v1::AxAgentRequest {
                base_url: Some("https://gateway.example.com/anthropic".into()),
                model: Some("a-model".into()),
                auth: Some("bearer".into()),
                apps: vec!["com.apple.Notes".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.apps, ["com.apple.TextEdit"]);
        assert_eq!(saved.auth, Auth::Bearer);
        assert!(config.moves_endpoint(&saved));
        assert!(config.moves_sessions(&saved, false));
        let saved = config
            .saved(&v1::AxAgentRequest {
                base_url: Some(DEFAULT_BASE_URL.into()),
                model: Some("another-model".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.base_url, "");
        // Only the model changed: live sessions keep working; a new key
        // ends them.
        assert!(!config.moves_endpoint(&saved));
        assert!(!config.moves_sessions(&saved, false));
        assert!(config.moves_sessions(&saved, true));
        for bad in [
            v1::AxAgentRequest {
                base_url: Some("http://example.com".into()),
                ..Default::default()
            },
            v1::AxAgentRequest {
                model: Some("a model".into()),
                ..Default::default()
            },
            v1::AxAgentRequest {
                auth: Some("basic".into()),
                ..Default::default()
            },
        ] {
            assert!(config.saved(&bad).is_err(), "{bad:?}");
        }
    }

    /// A SAVE changes only the fields it carries: what another client
    /// changed meanwhile stays.
    #[test]
    fn a_save_keeps_every_field_it_does_not_carry() {
        let config = Config {
            base_url: "https://gateway.example.com".into(),
            model: "model-1".into(),
            auth: Auth::Bearer,
            apps: vec!["com.apple.TextEdit".into()],
            allowlist_enabled: Some(true),
            recovery_images: true,
        };
        let saved = config
            .saved(&v1::AxAgentRequest {
                model: Some("model-2".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            saved,
            Config {
                model: "model-2".into(),
                ..config.clone()
            }
        );
        assert_eq!(config.saved(&Default::default()).unwrap(), config);
        // Present but empty: the default endpoint and the SDK's model.
        let saved = config
            .saved(&v1::AxAgentRequest {
                base_url: Some(" ".into()),
                model: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            (&*saved.base_url(), saved.model.as_str()),
            (DEFAULT_BASE_URL, "")
        );
        assert!(config.moves_endpoint(&saved));
    }

    /// Another spelling of the same API root is no move: the key and the
    /// sessions stay.
    #[test]
    fn the_same_root_spelled_another_way_is_no_move() {
        let default = Config::default();
        for same in [
            "https://api.anthropic.com/",
            "https://API.anthropic.com",
            "HTTPS://api.anthropic.com:443",
        ] {
            let saved = default
                .saved(&v1::AxAgentRequest {
                    base_url: Some(same.into()),
                    ..Default::default()
                })
                .unwrap();
            assert!(!default.moves_endpoint(&saved), "{same}");
            assert!(!default.moves_sessions(&saved, false), "{same}");
        }
        let gateway = Config {
            base_url: "https://gateway.example.com/anthropic".into(),
            ..Default::default()
        };
        let slash = Config {
            base_url: "https://gateway.example.com/anthropic/".into(),
            ..Default::default()
        };
        assert!(!gateway.moves_endpoint(&slash));
        for other in [
            "https://gateway.example.com",
            "https://gateway.example.com/other",
            "https://gateway.example.com:8443/anthropic",
        ] {
            let moved = Config {
                base_url: other.into(),
                ..Default::default()
            };
            assert!(gateway.moves_endpoint(&moved), "{other}");
        }
    }

    /// A root entered with its `/v1` is the same root: the gateway adds
    /// `/v1/…` itself. One saved that way before keeps its key, and its
    /// requests reach `/v1/messages`, not `/v1/v1/messages`.
    #[test]
    fn a_root_entered_with_its_v1_is_the_same_root() {
        let config = Config::default();
        let save = |base_url: &str| {
            config
                .saved(&v1::AxAgentRequest {
                    base_url: Some(base_url.into()),
                    ..Default::default()
                })
                .unwrap()
                .base_url
        };
        for (entered, stored) in [
            ("http://127.0.0.1:3425/v1", "http://127.0.0.1:3425"),
            (" http://127.0.0.1:3425/v1/ ", "http://127.0.0.1:3425"),
            ("http://127.0.0.1:3425/v1/v1", "http://127.0.0.1:3425"),
            (
                "https://gateway.example.com/anthropic/v1",
                "https://gateway.example.com/anthropic",
            ),
            ("https://api.anthropic.com/v1", ""),
        ] {
            assert_eq!(save(entered), stored, "{entered}");
        }
        // Only a final `/v1` segment goes.
        for kept in [
            "https://gateway.example.com/apiv1",
            "https://gateway.example.com/v1beta",
            "https://gateway.example.com/v2",
            "https://gateway.example.com/v1/anthropic",
            "https://v1.example.com",
        ] {
            assert_eq!(save(kept), kept);
        }
        // Saved before SAVE took the `/v1` off: read without it, so the
        // root that SAVE now stores is no move and needs no new key.
        let before = Config {
            base_url: "http://127.0.0.1:3425/v1".into(),
            ..Default::default()
        };
        let root = Config {
            base_url: "http://127.0.0.1:3425".into(),
            ..Default::default()
        };
        assert_eq!(before.base_url(), "http://127.0.0.1:3425");
        assert_eq!(
            before.status(true, true, None).base_url,
            "http://127.0.0.1:3425"
        );
        assert!(!before.moves_endpoint(&root));
        assert!(!before.moves_sessions(&root, false));
        let upstream = gateway_upstream(&before.endpoint().unwrap(), "/v1/messages");
        assert_eq!(
            upstream.map(String::from).as_deref(),
            Some("http://127.0.0.1:3425/v1/messages")
        );
    }

    #[test]
    fn the_list_changes_one_way_at_a_time() {
        let config = Config {
            base_url: "https://gateway.example.com".into(),
            apps: vec!["com.apple.TextEdit".into()],
            ..Default::default()
        };
        let more = config
            .allowed(&["com.apple.Notes".into(), "com.apple.TextEdit".into()])
            .unwrap();
        assert_eq!(more.apps, ["com.apple.TextEdit", "com.apple.Notes"]);
        assert_eq!(more.base_url, config.base_url);
        assert!(!config.moves_sessions(&more, false));
        let fewer = more
            .removed(&["com.apple.TextEdit".into(), "com.example.absent".into()])
            .unwrap();
        assert_eq!(fewer.apps, ["com.apple.Notes"]);
        assert!(config.allowed(&["nope".into()]).is_err());
        assert!(config.removed(&["a b".into()]).is_err());
        let many: Vec<String> = (0..=MAX_APPS)
            .map(|i| format!("com.example.a{i}"))
            .collect();
        assert!(config.allowed(&many).is_err());
    }

    #[test]
    fn a_background_key_through_accessibility_is_unknown() {
        use crate::native_key::Route;
        assert_eq!(
            key_sent(Route::Accessibility, true),
            Acted::Applied { value: None }
        );
        assert_eq!(
            key_sent(Route::Process, false),
            Acted::Applied { value: None }
        );
        assert!(matches!(
            key_sent(Route::Accessibility, false),
            Acted::Unknown(_)
        ));
    }

    #[test]
    fn references_round_trip_and_reject_anything_else() {
        let r = Ref::parse("c12.345").unwrap();
        assert_eq!(
            r,
            Ref {
                capture: 12,
                index: 345
            }
        );
        assert_eq!(r.to_string(), "c12.345");
        for bad in [
            "",
            "12.3",
            "c12",
            "c.3",
            "c12.",
            "c1.2.3",
            "c-1.2",
            "c1.x",
            "c99999999999999999999.1",
        ] {
            assert!(Ref::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn secure_text_and_everything_inside_it_has_no_value_and_takes_no_writes() {
        let mut nodes = vec![
            node(0, "AXWindow"),
            Node {
                subrole: SECURE.into(),
                value: "hunter2".into(),
                value_settable: true,
                ..node(1, "AXTextField")
            },
            Node {
                value: "inner".into(),
                ..node(2, "AXStaticText")
            },
            Node {
                value: "after".into(),
                ..node(1, "AXTextField")
            },
        ];
        nodes[3].value_settable = true;
        assert_eq!(secure_flags(&nodes), [false, true, true, false]);
        let projected = project(4, &nodes);
        assert_eq!(projected[1].value, "");
        assert!(projected[1].secure && !projected[1].value_settable);
        assert_eq!(projected[2].value, "");
        assert_eq!(projected[3].value, "after");
        assert_eq!(projected[3].r#ref, "c4.3");
        let reference = Ref {
            capture: 4,
            index: 1,
        };
        for act in [Act::Focus, Act::SetValue("x".into()), Act::Key(Key::Return)] {
            assert!(act.check(reference, &nodes[1], true).is_err(), "{act:?}");
        }
        assert!(
            Act::SetValue("x".into())
                .check(reference, &nodes[3], false)
                .is_ok()
        );
    }

    #[test]
    fn projection_clips_long_strings() {
        let long = "x".repeat(MAX_TEXT + 50);
        let nodes = [Node {
            title: long,
            ..node(0, "AXButton")
        }];
        let title = &project(1, &nodes)[0].title;
        assert_eq!(title.chars().count(), MAX_TEXT + 1);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn writes_need_an_enabled_element_that_offers_them() {
        let reference = Ref {
            capture: 1,
            index: 0,
        };
        let button = Node {
            actions: vec!["AXPress".into()],
            ..node(1, "AXButton")
        };
        assert!(Act::Press.check(reference, &button, false).is_ok());
        assert!(
            Act::Press
                .check(reference, &node(1, "AXGroup"), false)
                .is_err()
        );
        let disabled = Node {
            enabled: false,
            ..button.clone()
        };
        assert!(Act::Press.check(reference, &disabled, false).is_err());
        assert!(
            Act::SetValue("x".into())
                .check(reference, &button, false)
                .is_err()
        );
    }

    #[test]
    fn requests_name_their_write_and_reject_unknown_keys_and_long_text() {
        use v1::ax_request::Verb;
        let request = |verb: Verb, key: &str, text: String| v1::AxRequest {
            verb: verb as i32,
            key: key.into(),
            text,
            ..Default::default()
        };
        assert_eq!(
            Act::of(&request(Verb::Apps, "", String::new())).unwrap(),
            None
        );
        assert_eq!(
            Act::of(&request(Verb::Key, "Return", String::new())).unwrap(),
            Some(Act::Key(Key::Return))
        );
        assert_eq!(
            Act::of(&request(Verb::Key, "escape", String::new())).unwrap(),
            Some(Act::Key(Key::Escape))
        );
        assert!(Act::of(&request(Verb::Key, "cmd+q", String::new())).is_err());
        assert!(Act::of(&request(Verb::SetValue, "", "x".repeat(MAX_SET_TEXT + 1))).is_err());
        assert!(
            Act::of(&v1::AxRequest {
                verb: 99,
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn an_op_id_acts_once_and_never_for_another_body() {
        let mut ops = Ops::default();
        assert_eq!(ops.begin("op", "press c1.2"), Begin::Fresh);
        // Before it finishes, a repeat gets UNKNOWN and does not act.
        let Begin::Repeat(pending) = ops.begin("op", "press c1.2") else {
            panic!("not a repeat");
        };
        assert_eq!(pending.status, v1::ax_outcome::Status::Unknown as i32);
        assert!(pending.repeated);
        ops.finish(
            "op",
            &outcome(v1::ax_outcome::Status::Applied, "op", display!(ax::APPLIED)),
        );
        let Begin::Repeat(done) = ops.begin("op", "press c1.2") else {
            panic!("not a repeat");
        };
        assert_eq!(done.status, v1::ax_outcome::Status::Applied as i32);
        assert_eq!(ops.begin("op", "press c1.3"), Begin::Different);
        for i in 0..OPS_KEPT {
            ops.begin(&format!("other-{i}"), "x");
        }
        assert_eq!(ops.begin("op", "press c1.3"), Begin::Fresh);
    }

    #[test]
    fn the_gateway_forwards_only_the_versioned_api_without_caller_credentials() {
        assert!(gateway_path_allowed("/v1/messages"));
        assert!(gateway_path_allowed("/v1/messages/count_tokens"));
        for bad in [
            "/",
            "/v2/messages",
            "/v1/../admin",
            "/api/oauth",
            "v1/messages",
            "/v1/%2e%2e/x",
            "/v1/..;/admin",
            "/v1/.;/x",
            "/v1/messages;x=1",
            "/v1/.hidden",
            "/v1/..:/x",
            "/v1/..\\..\\x",
            "/v1/.\\x",
            "/v1/a b",
            "/v1/\u{e9}",
        ] {
            assert!(!gateway_path_allowed(bad), "{bad}");
        }
        for name in [
            "Authorization",
            "x-api-key",
            "Host",
            "Connection",
            "Cookie",
            "Transfer-Encoding",
        ] {
            assert!(gateway_drops_header(name), "{name}");
        }
        for name in [
            "anthropic-version",
            "anthropic-beta",
            "content-type",
            "accept",
        ] {
            assert!(!gateway_drops_header(name), "{name}");
        }
        let base = url::Url::parse("https://gateway.example.com/anthropic/").unwrap();
        assert_eq!(
            gateway_upstream(&base, "/v1/messages?beta=true").map(String::from),
            Some("https://gateway.example.com/anthropic/v1/messages?beta=true".into())
        );
        // Whatever the path check let through, the parsed URL must stay
        // under the API root on the same host.
        for bad in [
            "/v1/..\\..\\x",
            "/v1/../../x",
            "/v1/x@evil.example/",
            "@evil.example/v1/x",
        ] {
            let upstream = gateway_upstream(&base, bad);
            assert!(
                upstream
                    .as_ref()
                    .is_none_or(|url| url.host_str() == Some("gateway.example.com")
                        && url.path().starts_with("/anthropic/v1/")),
                "{bad}: {upstream:?}"
            );
        }
        assert!(gateway_upstream(&base, "/v1/..\\..\\x").is_none());
        assert_eq!(gateway_token(Some("t"), Some("Bearer u")), Some("t"));
        assert_eq!(gateway_token(None, Some("Bearer u")), Some("u"));
        assert_eq!(gateway_token(None, Some("Basic u")), None);
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abd", "abc"));
        assert!(!token_matches("ab", "abc"));
        assert_eq!(
            Auth::Bearer.header("k"),
            ("authorization", "Bearer k".into())
        );
        assert_eq!(Auth::ApiKey.header("k"), ("x-api-key", "k".into()));
    }
}
