//! Local provider extensions. Configuration carries opaque bindings only.
//! Discovery reads inert manifests. Only a local owner can initiate a login.
use super::{Error, credential, failed, invalid};
use bytes::Bytes;
use muster_proto::v1::{LlmAdapter, LlmConfig, LlmGateway, LlmMember};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    protocol: String,
    models: Vec<String>,
    #[serde(default)]
    request: String,
    #[serde(default)]
    tools: bool,
    #[serde(default)]
    sso: bool,
}
struct Plugin {
    info: LlmAdapter,
    directory: PathBuf,
    request: String,
}

#[cfg(unix)]
fn private(path: &Path, dir: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.symlink_metadata().is_ok_and(|m| {
        // SAFETY: geteuid takes no arguments.
        let uid = unsafe { libc::geteuid() };
        m.uid() == uid
            && if dir {
                m.is_dir() && m.mode() & 0o077 == 0
            } else {
                m.is_file() && m.mode() & 0o022 == 0
            }
    })
}
#[cfg(not(unix))]
fn private(_: &Path, _: bool) -> bool {
    false
}

// An owner-installed link may encode the login binding in argv[0].
// Validate its target, but keep the original name when starting it.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.metadata().is_ok_and(|m| {
        // SAFETY: geteuid takes no arguments.
        let uid = unsafe { libc::geteuid() };
        m.uid() == uid && m.is_file() && m.mode() & 0o122 == 0o100
    })
}
#[cfg(not(unix))]
fn executable(_: &Path) -> bool {
    false
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn load(directory: PathBuf) -> Option<Plugin> {
    let id = directory.file_name()?.to_str()?;
    let path = directory.join("provider.json");
    if !identifier(id) || !private(&directory, true) || !private(&path, false) {
        return None;
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(32769)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > 32768 {
        return None;
    }
    let m: Manifest = serde_json::from_slice(&data).ok()?;
    super::plan::protocol(&m.protocol).ok()?;
    if m.name.trim().is_empty()
        || m.name.len() > 80
        || m.name.chars().any(char::is_control)
        || m.models.is_empty()
        || m.models.len() > 128
        || m.models
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != m.models.len()
        || m.models.iter().any(|model| {
            model.is_empty()
                || muster_agent::ax_agent::checked_model(model).as_ref().ok() != Some(model)
        })
        || (m.sso
            && (!private(&directory.join("login"), false) || !executable(&directory.join("login"))))
        || (m.request.is_empty() && !m.sso)
        || (!m.request.is_empty()
            && (!identifier(&m.request)
                || m.request == "login"
                || !executable(&directory.join(&m.request))))
    {
        return None;
    }
    let revision = hex::encode(
        Sha256::new()
            .chain_update(id)
            .chain_update([0])
            .chain_update(&data)
            .finalize(),
    );
    let binding = if m.request.is_empty() {
        String::new()
    } else {
        revision.clone()
    };
    Some(Plugin {
        info: LlmAdapter {
            id: id.to_owned(),
            name: m.name,
            binding,
            protocol: m.protocol,
            models: m.models,
            tools: m.tools,
            sso: m.sso,
            revision,
        },
        directory,
        request: m.request,
    })
}
fn installed(root: &Path) -> Vec<Plugin> {
    if !private(root, true) {
        return vec![];
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return vec![];
    };
    let mut v: Vec<_> = entries
        .flatten()
        .take(64)
        .filter_map(|e| load(e.path()))
        .collect();
    v.sort_by(|a, b| a.info.id.cmp(&b.info.id));
    v
}
fn registry() -> Vec<Plugin> {
    // Unit tests never discover or execute the developer's extensions.
    if cfg!(test) {
        return vec![];
    }
    std::env::home_dir()
        .filter(|p| p.is_absolute())
        .map(|home| installed(&home.join(".config/muster/providers")))
        .unwrap_or_default()
}
pub(super) fn catalog() -> Vec<LlmAdapter> {
    registry().into_iter().map(|p| p.info).collect()
}
fn bound(g: &LlmGateway) -> Result<Plugin, Error> {
    registry()
        .into_iter()
        .find(|p| !g.adapter.is_empty() && p.info.binding == g.adapter)
        .ok_or_else(credential)
}
pub(super) fn models(g: &LlmGateway) -> Result<Vec<String>, Error> {
    Ok(bound(g)?.info.models)
}
fn accepts(p: &LlmAdapter, m: &LlmMember) -> bool {
    p.protocol == m.protocol && p.models.contains(&m.model) && (!m.tools || p.tools) && !m.images
}
pub(super) fn validate(g: &LlmGateway, c: &LlmConfig, old: &LlmConfig) -> Result<(), Error> {
    let p = match bound(g) {
        Ok(p) => p,
        // A removed plugin must not prevent editing unrelated settings.
        Err(_)
            if old
                .gateways
                .iter()
                .any(|o| o.id == g.id && o.adapter == g.adapter) =>
        {
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if c.routes
        .iter()
        .flat_map(|r| &r.members)
        .any(|m| m.gateway == g.id && !accepts(&p.info, m))
    {
        return Err(invalid());
    }
    Ok(())
}
fn command(path: PathBuf) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .current_dir("/")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in ["HOME", "USER", "LANG", "TMPDIR"] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    cmd.env("PATH", "/usr/bin:/bin");
    cmd
}
pub(super) async fn login(revision: &str) -> Result<(), Error> {
    static LOGIN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = LOGIN.try_lock().map_err(|_| failed())?;
    let p = registry()
        .into_iter()
        .find(|p| p.info.sso && p.info.revision == revision)
        .ok_or_else(invalid)?;
    let result = timeout(
        Duration::from_secs(330),
        command(p.directory.join("login")).status(),
    )
    .await
    .map_err(|_| failed())?
    .map_err(|_| failed())?;
    if !result.success()
        || !registry()
            .iter()
            .any(|n| n.info.id == p.info.id && !n.info.binding.is_empty())
    {
        return Err(credential());
    }
    Ok(())
}

pub(super) struct Output {
    child: Child,
    stdout: ChildStdout,
}
pub(super) async fn invoke(g: &LlmGateway, m: &LlmMember, body: String) -> Result<Output, Error> {
    let p = bound(g)?;
    if !accepts(&p.info, m) {
        return Err(invalid());
    }
    spawn(&p, body).await
}
async fn spawn(p: &Plugin, body: String) -> Result<Output, Error> {
    let mut child = command(p.directory.join(&p.request))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| failed())?;
    let mut stdin = child.stdin.take().ok_or_else(failed)?;
    stdin
        .write_all(body.as_bytes())
        .await
        .map_err(|_| failed())?;
    drop(stdin);
    let stdout = child.stdout.take().ok_or_else(failed)?;
    Ok(Output { child, stdout })
}
impl Output {
    pub(super) async fn chunk(&mut self) -> io::Result<Option<Bytes>> {
        let mut buf = vec![0; 16384];
        let n = self.stdout.read(&mut buf).await?;
        if n > 0 {
            buf.truncate(n);
            return Ok(Some(buf.into()));
        }
        if !self.child.wait().await?.success() {
            return Err(io::Error::other("provider failed"));
        }
        Ok(None)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("sample");
        fs::create_dir(&dir).unwrap();
        for path in [root.path(), &dir] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        for file in ["run", "other", "login"] {
            fs::write(dir.join(file), "#!/bin/sh\n[ -z \"$UNTRUSTED\" ] && cat\n").unwrap();
            fs::set_permissions(dir.join(file), fs::Permissions::from_mode(0o700)).unwrap();
        }
        (root, dir)
    }
    fn manifest(dir: &Path, name: &str) {
        let doc = serde_json::json!({
          "name":"Sample","protocol":"messages","models":["demo"],"request":name,"sso":true
        });
        fs::write(dir.join("provider.json"), doc.to_string()).unwrap();
    }
    #[test]
    fn discovery_requires_private_root_and_account_bound_names() {
        let (root, dir) = fixture();
        manifest(&dir, "../run");
        assert!(installed(root.path()).is_empty());
        manifest(&dir, "");
        assert!(installed(root.path())[0].info.binding.is_empty());
        manifest(&dir, "run");
        let first = installed(root.path()).remove(0).info;
        manifest(&dir, "other");
        assert_ne!(first.binding, installed(root.path())[0].info.binding);
        let mut m = LlmMember {
            model: "demo".into(),
            protocol: "messages".into(),
            ..Default::default()
        };
        assert!(accepts(&first, &m));
        m.tools = true;
        assert!(!accepts(&first, &m));
        fs::set_permissions(dir.join("other"), fs::Permissions::from_mode(0o777)).unwrap();
        assert!(installed(root.path()).is_empty());
        manifest(&dir, "run");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(installed(root.path()).is_empty());
    }
    #[tokio::test]
    async fn no_http_listener_or_shell_arguments_for_provider_requests() {
        let (root, dir) = fixture();
        manifest(&dir, "run");
        let plugin = installed(root.path()).remove(0);
        let data = r#"{"model":"demo","messages":[]}"#;
        let mut output = spawn(&plugin, data.to_owned()).await.unwrap();
        let mut bytes = vec![];
        while let Some(chunk) = output.chunk().await.unwrap() {
            bytes.extend_from_slice(&chunk)
        }
        assert_eq!(bytes, data.as_bytes());
    }
    #[test]
    fn adapters_are_external_route_only_and_never_take_keys() {
        let g = LlmGateway {
            id: "p".into(),
            name: "Example".into(),
            adapter: "a".repeat(64),
            ..Default::default()
        };
        let mut c = LlmConfig {
            gateways: vec![g.clone()],
            ..Default::default()
        };
        let settings = super::super::Settings::default();
        assert!(
            settings
                .updated(c.clone(), &[("p".to_string(), "fake".to_string())].into())
                .is_err()
        );
        c.ax_gateway = "p".into();
        assert!(super::super::normalize(c.clone()).is_err());
        c.ax_gateway.clear();
        c.routes.push(muster_proto::v1::LlmRoute {
            id: "r".into(),
            name: "Test".into(),
            members: vec![LlmMember {
                gateway: "p".into(),
                model: "demo".into(),
                protocol: "chat".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(super::super::normalize(c.clone()).is_err());
        c.routes[0].allow_external = true;
        assert!(super::super::normalize(c.clone()).is_ok());
        c.gateways[0].base_url = "https://example.org".into();
        assert!(super::super::normalize(c).is_err());
    }
}
