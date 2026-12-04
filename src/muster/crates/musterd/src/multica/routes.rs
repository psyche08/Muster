//! Per-provider runtime routes: the host inventory they are checked against
//! and the read-only projection Settings renders (ADR 0374). Validation and
//! the destination policy live in `muster_agent::native_runtime`.
use super::*;
use native_runtime::{Destination, Inventory, Route, RouteKind};
use v1::multica_route::Kind;

/// The providers the bridge serves, in the order Settings lists them.
pub(super) const PROVIDERS: [&str; 2] = ["codex", "claude"];

/// Whether `provider`'s desktop application is installed, from Launch
/// Services; nothing is launched. `None` when the inventory is unreadable.
pub(super) fn desktop_installed(provider: &str) -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        muster_core::apps::app(provider)
            .and_then(|a| muster_platform::macos::automation::installed(a.bundle_id))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = provider;
        Some(false)
    }
}

/// What this Mac offers `provider` now.
pub(super) fn inventory(provider: &str) -> Inventory {
    #[cfg(target_os = "macos")]
    let orca = (provider == "codex")
        .then(|| {
            muster_platform::macos::automation::installed(muster_core::apps::ORCA_IDE.bundle_id)
        })
        .flatten();
    #[cfg(not(target_os = "macos"))]
    let orca = None;
    Inventory::probe(provider, desktop_installed(provider), orca)
}

/// The host directories the container can write: the data root, the shared
/// path it is mounted at, and the workspaces root.
pub(super) fn mounted_roots(c: &Config) -> Vec<PathBuf> {
    [c.data_dir.clone(), c.mount_dir.clone(), workspaces(c)]
        .into_iter()
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Whether the bridge may run `program` for a task: an absolute native
/// executable outside every root the container can write, both by the path
/// it is named by and by the file that path resolves to. A container that can
/// replace a program, or a link to one, could otherwise run code on the host.
pub(super) fn pinnable(program: &Path, roots: &[PathBuf]) -> bool {
    if !program.is_absolute() || !native_runtime::native_executable(program) {
        return false;
    }
    let Ok(resolved) = program.canonicalize() else {
        return false;
    };
    roots.iter().all(|root| {
        let canonical = root.canonicalize().ok();
        [program, resolved.as_path()].into_iter().all(|path| {
            !path.starts_with(root) && canonical.as_ref().is_none_or(|c| !path.starts_with(c))
        })
    })
}

/// The destination a new task takes under `route`: the policy of
/// [`native_runtime::route_destination`], where a program the container can
/// write is unavailable rather than run.
pub(super) fn resolve(
    route: &Route,
    inventory: &Inventory,
    roots: &[PathBuf],
) -> Result<Destination, Error> {
    Ok(match native_runtime::route_destination(route, inventory)? {
        Destination::Cli(program) | Destination::Gateway { program, .. }
            if !pinnable(&program, roots) =>
        {
            Destination::Unavailable
        }
        destination => destination,
    })
}

pub(super) fn route_kind(kind: Kind) -> RouteKind {
    match kind {
        Kind::Auto => RouteKind::Auto,
        Kind::Desktop => RouteKind::Desktop,
        Kind::Cli => RouteKind::Cli,
        Kind::Orca => RouteKind::Orca,
        Kind::Catboss => RouteKind::Catboss,
        Kind::Custom => RouteKind::Custom,
    }
}

fn proto_kind(kind: RouteKind) -> Kind {
    match kind {
        RouteKind::Auto => Kind::Auto,
        RouteKind::Desktop => Kind::Desktop,
        RouteKind::Cli => Kind::Cli,
        RouteKind::Orca => Kind::Orca,
        RouteKind::Catboss => Kind::Catboss,
        RouteKind::Custom => Kind::Custom,
    }
}

/// Every provider's route as Settings shows it.
pub(super) fn statuses(c: &Config) -> Vec<v1::MulticaRouteStatus> {
    PROVIDERS
        .iter()
        .map(|provider| status(provider, c, &inventory(provider)))
        .collect()
}

fn label(provider: &str) -> &str {
    muster_core::apps::app(provider)
        .map(|app| app.agent_label)
        .unwrap_or(provider)
}

fn describe(destination: &Destination, label: &str) -> String {
    match destination {
        Destination::Desktop => format!("{label} 桌面 App"),
        Destination::Cli(program) => format!("CLI：{}", program.display()),
        Destination::Gateway { program, model } => {
            format!("CatBoss 模型 {model} · CLI：{}", program.display())
        }
        Destination::Unavailable => "不可用".into(),
    }
}

/// Whether a choice can take tasks, and its detail: what it runs, or why not.
type Usable = (bool, String);

fn choice(kind: RouteKind, title: impl Into<String>, usable: Usable) -> v1::MulticaRouteChoice {
    v1::MulticaRouteChoice {
        kind: proto_kind(kind) as i32,
        title: title.into(),
        available: usable.0,
        detail: usable.1,
    }
}

const MISSING_CLI: &str = "没有找到原生 CLI（不接受脚本或 Node 包装）";

/// A host program a choice would run, checked by the rule a pinned task is
/// resumed under.
fn program(path: Option<&Path>, roots: &[PathBuf], missing: &str) -> Usable {
    match path {
        None => (false, missing.to_owned()),
        Some(path) if !native_runtime::native_executable(path) => (
            false,
            format!(
                "{}：不存在或不是原生可执行文件（不接受脚本或 Node 包装）",
                path.display()
            ),
        ),
        Some(path) if !pinnable(path, roots) => (
            false,
            format!(
                "{}：位于 Multica 容器可写入的目录中，不能使用",
                path.display()
            ),
        ),
        Some(path) => (true, path.display().to_string()),
    }
}

fn status(provider: &str, c: &Config, inventory: &Inventory) -> v1::MulticaRouteStatus {
    let label = label(provider);
    let roots = mounted_roots(c);
    let configured = c.route(provider);
    let route = configured.clone().unwrap_or_default();
    let auto = match resolve(&Route::default(), inventory, &roots) {
        Ok(destination) => format!("当前：{}", describe(&destination, label)),
        Err(error) => error.to_string(),
    };
    let mut choices = vec![
        choice(
            RouteKind::Auto,
            "自动（桌面 App 优先，其次 CLI）",
            (true, auto),
        ),
        choice(
            RouteKind::Desktop,
            format!("{label} 桌面 App（订阅账号）"),
            (
                inventory.desktop == Some(true),
                match inventory.desktop {
                    Some(true) => "已安装",
                    Some(false) => "未安装",
                    None => "无法读取应用清单",
                }
                .into(),
            ),
        ),
        choice(
            RouteKind::Cli,
            format!("{label} CLI（本机登录的账号）"),
            program(inventory.cli.as_deref(), &roots, MISSING_CLI),
        ),
    ];
    // Orca bundles no Codex CLI. Offer it only when its codex was found, or
    // when it is the stored choice and must stay visible.
    if provider == "codex" && (inventory.orca.is_some() || route.kind == RouteKind::Orca) {
        let (available, detail) = program(
            inventory.orca.as_deref(),
            &roots,
            "Orca 未安装，或没有找到独立的原生 codex",
        );
        let detail = if available {
            format!("{detail}（Orca 未内置 codex，这是它的终端会运行的独立 codex）")
        } else {
            detail
        };
        choices.push(choice(
            RouteKind::Orca,
            "Orca 的 codex CLI",
            (available, detail),
        ));
    }
    // CatBoss needs the native CLI and a valid gateway port, the same rule
    // validation and new tasks apply.
    let catboss = match inventory.catboss() {
        Err(None) => (false, MISSING_CLI.to_owned()),
        Err(Some(port)) => (false, port.to_owned()),
        Ok((cli, port)) => match program(Some(cli), &roots, MISSING_CLI) {
            (true, cli) => (
                true,
                format!("经本机 127.0.0.1:{port} 网关，使用独立的 CLI 配置；CLI：{cli}"),
            ),
            refused => refused,
        },
    };
    choices.push(choice(RouteKind::Catboss, "CatBoss 网关", catboss));
    choices.push(choice(
        RouteKind::Custom,
        "自定义可执行文件",
        (
            true,
            "本机原生可执行文件的绝对路径；不接受脚本或 Node 包装，也不能位于 Multica 数据目录或工作区中".into(),
        ),
    ));
    // Why the stored explicit route cannot take a task now.
    let reason = match route.kind {
        RouteKind::Custom => program(Some(&route.custom_path), &roots, "").1,
        kind => choices
            .iter()
            .find(|choice| choice.kind == proto_kind(kind) as i32 && !choice.available)
            .map(|choice| choice.detail.clone())
            .unwrap_or_default(),
    };
    let (effective, message) = match configured
        .as_ref()
        .map(|route| resolve(route, inventory, &roots))
    {
        None => (
            describe(&Destination::Unavailable, label),
            "已保存的通道无法识别（可能来自更新版本的 Muster）；新任务会被拒绝，请重新选择".into(),
        ),
        Some(Ok(Destination::Unavailable)) if route.kind == RouteKind::Auto => (
            describe(&Destination::Unavailable, label),
            "没有可用的桌面 App 或 CLI；新任务会被拒绝".into(),
        ),
        Some(Ok(Destination::Unavailable)) => (
            describe(&Destination::Unavailable, label),
            if reason.is_empty() {
                "所选通道当前不可用；新任务会被拒绝，不会改走其他通道".into()
            } else {
                format!("所选通道当前不可用；新任务会被拒绝，不会改走其他通道。原因：{reason}")
            },
        ),
        Some(Ok(destination)) => (describe(&destination, label), String::new()),
        Some(Err(error)) => ("无法判断".into(), error.to_string()),
    };
    v1::MulticaRouteStatus {
        provider: provider.into(),
        title: label.into(),
        route: Some(v1::MulticaRoute {
            provider: provider.into(),
            kind: proto_kind(route.kind) as i32,
            catboss_model: route.catboss_model,
            custom_path: route.custom_path.to_string_lossy().into_owned(),
        }),
        choices,
        effective,
        message,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Native and script executables outside any mounted root, and a data
    /// root the container would mount.
    struct Host {
        dir: tempfile::TempDir,
        cli: PathBuf,
        orca: PathBuf,
        script: PathBuf,
    }

    fn executable(path: &Path, bytes: &[u8]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }

    fn fixtures() -> Host {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("host-bin");
        Host {
            cli: executable(&bin.join("fixture-cli"), b"\xcf\xfa\xed\xfe"),
            orca: executable(&bin.join("fixture-orca-codex"), b"\xcf\xfa\xed\xfe"),
            script: executable(&bin.join("fixture-script"), b"#!/bin/sh\n"),
            dir,
        }
    }

    fn host(desktop: Option<bool>, cli: Option<&Path>, orca: Option<&Path>) -> Inventory {
        Inventory {
            desktop,
            cli: cli.map(Path::to_path_buf),
            orca: orca.map(Path::to_path_buf),
            catboss_port: Ok(3425),
        }
    }

    fn kinds(status: &v1::MulticaRouteStatus) -> Vec<(Kind, bool)> {
        status
            .choices
            .iter()
            .map(|c| (Kind::try_from(c.kind).unwrap(), c.available))
            .collect()
    }

    fn detail(status: &v1::MulticaRouteStatus, kind: Kind) -> &str {
        &status
            .choices
            .iter()
            .find(|c| c.kind == kind as i32)
            .unwrap()
            .detail
    }

    #[test]
    fn proto_kinds_map_one_to_one() {
        for kind in RouteKind::ALL {
            assert_eq!(route_kind(proto_kind(kind)), kind);
        }
    }

    #[test]
    fn an_unconfigured_provider_projects_the_automatic_route() {
        let f = fixtures();
        let c = Config::default();
        let codex = status("codex", &c, &host(Some(true), Some(&f.cli), Some(&f.orca)));
        assert_eq!(codex.title, "Codex");
        assert_eq!(codex.route.as_ref().unwrap().kind, Kind::Auto as i32);
        assert_eq!(codex.effective, "Codex 桌面 App");
        assert!(codex.message.is_empty());
        assert_eq!(
            kinds(&codex),
            [
                (Kind::Auto, true),
                (Kind::Desktop, true),
                (Kind::Cli, true),
                (Kind::Orca, true),
                (Kind::Catboss, true),
                (Kind::Custom, true),
            ]
        );
        // Claude never offers Orca, and a missing CLI disables CLI and CatBoss.
        let claude = status("claude", &c, &host(Some(false), None, None));
        assert_eq!(
            kinds(&claude),
            [
                (Kind::Auto, true),
                (Kind::Desktop, false),
                (Kind::Cli, false),
                (Kind::Catboss, false),
                (Kind::Custom, true),
            ]
        );
        assert_eq!(claude.effective, "不可用");
        assert!(!claude.message.is_empty());
    }

    #[test]
    fn a_stored_route_is_projected_and_reports_when_it_cannot_take_tasks() {
        let f = fixtures();
        let mut c = Config::default();
        c.set_route(
            "codex",
            &Route {
                kind: RouteKind::Catboss,
                catboss_model: "example/coding".into(),
                ..Default::default()
            },
        );
        let mut installed = host(Some(true), Some(&f.cli), None);
        let codex = status("codex", &c, &installed);
        let route = codex.route.as_ref().unwrap();
        assert_eq!(route.kind, Kind::Catboss as i32);
        assert_eq!(route.catboss_model, "example/coding");
        assert_eq!(
            codex.effective,
            format!("CatBoss 模型 example/coding · CLI：{}", f.cli.display())
        );
        assert!(codex.message.is_empty());
        // Orca was not found and is not the stored choice: it is hidden.
        assert!(!kinds(&codex).iter().any(|(kind, _)| *kind == Kind::Orca));

        // An invalid gateway port makes CatBoss unavailable, with the reason.
        installed.catboss_port = Err("fixture port".into());
        let bad_port = status("codex", &c, &installed);
        assert!(kinds(&bad_port).contains(&(Kind::Catboss, false)));
        assert_eq!(detail(&bad_port, Kind::Catboss), "fixture port");
        assert_eq!(bad_port.effective, "不可用");
        assert!(bad_port.message.contains("fixture port"), "{bad_port:?}");
        installed.catboss_port = Ok(3425);

        // A script CLI is never used, by CatBoss or by the CLI route.
        let script = status("codex", &c, &host(Some(true), Some(&f.script), None));
        assert!(kinds(&script).contains(&(Kind::Cli, false)));
        assert!(kinds(&script).contains(&(Kind::Catboss, false)));
        assert_eq!(script.effective, "不可用");
        assert!(script.message.contains(MISSING_CLI), "{script:?}");

        // An explicit route whose runtime disappeared refuses new tasks.
        c.set_route(
            "codex",
            &Route {
                kind: RouteKind::Orca,
                ..Default::default()
            },
        );
        let codex = status("codex", &c, &installed);
        assert_eq!(codex.effective, "不可用");
        assert!(codex.message.contains("不会改走其他通道"));
        assert!(codex.message.contains("Orca 未安装"), "{codex:?}");
        assert!(kinds(&codex).contains(&(Kind::Orca, false)));

        // A kind from a newer daemon is refused, never read as automatic.
        c.routes.insert(
            "claude".into(),
            RouteConfig {
                kind: "future-route".into(),
                ..Default::default()
            },
        );
        let claude = status("claude", &c, &installed);
        assert_eq!(claude.effective, "不可用");
        assert!(claude.message.contains("无法识别"));
    }

    /// ADR 0374, live: on a Mac with the CatBoss gateway and native CLIs, the
    /// inventory the daemon builds offers CatBoss for both providers, a
    /// CatBoss route is accepted, and it is the effective route. Run with
    /// `MUSTER_LIVE_CATBOSS=1 cargo test -p musterd catboss_live -- --ignored`.
    #[test]
    #[ignore = "requires the CatBoss gateway and native CLIs on this Mac"]
    fn catboss_live_inventory_offers_and_resolves_the_gateway_route() {
        if std::env::var("MUSTER_LIVE_CATBOSS").as_deref() != Ok("1") {
            eprintln!("MUSTER_LIVE_CATBOSS is not 1; skipping the live CatBoss check");
            return;
        }
        let data = tempfile::tempdir().unwrap();
        let mut c = Config {
            data_dir: data.path().to_string_lossy().into_owned(),
            managed: true,
            ..Default::default()
        };
        let models = [
            ("codex", "codex/gpt-5.6-luna"),
            ("claude", "claude/claude-haiku-5-5"),
        ];
        for (provider, model) in models {
            let route = Route {
                kind: RouteKind::Catboss,
                catboss_model: model.into(),
                ..Default::default()
            };
            let stored =
                native_runtime::validate_route(provider, route.clone(), &inventory(provider))
                    .unwrap_or_else(|e| panic!("{provider}: CatBoss route refused: {e}"));
            assert_eq!(stored, route);
            c.set_route(provider, &stored);
        }
        let roots = mounted_roots(&c);
        // The projection Settings reads, built the way the daemon builds it.
        let shown = statuses(&c);
        assert_eq!(shown.len(), models.len());
        for ((provider, model), status) in models.into_iter().zip(&shown) {
            assert_eq!(status.provider, provider);
            let inventory = inventory(provider);
            let (program, port) = inventory
                .catboss()
                .unwrap_or_else(|e| panic!("{provider}: CatBoss unavailable: {e:?}"));
            assert!(
                kinds(status).contains(&(Kind::Catboss, true)),
                "{provider}: {status:?}"
            );
            let detail = detail(status, Kind::Catboss);
            assert!(detail.contains(&format!("127.0.0.1:{port}")), "{detail}");
            assert!(detail.contains(&program.display().to_string()), "{detail}");
            let route = status.route.as_ref().unwrap();
            assert_eq!(
                (route.kind, route.catboss_model.as_str()),
                (Kind::Catboss as i32, model)
            );
            assert_eq!(
                status.effective,
                format!("CatBoss 模型 {model} · CLI：{}", program.display())
            );
            assert!(status.message.is_empty(), "{status:?}");
            assert_eq!(
                resolve(&c.route(provider).unwrap(), &inventory, &roots).unwrap(),
                Destination::Gateway {
                    program: program.to_path_buf(),
                    model: model.into(),
                }
            );
            eprintln!(
                "{provider}: CatBoss available; effective {}",
                status.effective
            );
        }
    }

    #[test]
    fn programs_the_container_can_write_are_never_offered_or_run() {
        use std::os::unix::fs::symlink;
        let f = fixtures();
        let data = f.dir.path().join("Multica");
        let mut c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            managed: true,
            ..Default::default()
        };
        let roots = mounted_roots(&c);
        assert_eq!(roots, [data.clone(), data.join("workspaces")]);
        let inside = executable(&data.join("bin/codex"), b"\xcf\xfa\xed\xfe");
        let workspace = executable(&data.join("workspaces/w/codex"), b"\xcf\xfa\xed\xfe");
        // A link outside the roots to a program inside them, and a link
        // inside them to a program outside, are both refused.
        let outward = f.dir.path().join("host-bin/outward-codex");
        symlink(&inside, &outward).unwrap();
        let inward = data.join("bin/inward-codex");
        symlink(&f.cli, &inward).unwrap();
        for refused in [&inside, &workspace, &outward, &inward, &f.script] {
            assert!(!pinnable(refused, &roots), "{}", refused.display());
        }
        assert!(!pinnable(Path::new("host-bin/fixture-cli"), &roots));
        assert!(pinnable(&f.cli, &roots));

        let writable = host(Some(false), Some(&inside), Some(&workspace));
        let codex = status("codex", &c, &writable);
        assert_eq!(codex.effective, "不可用");
        for kind in [Kind::Cli, Kind::Orca, Kind::Catboss] {
            assert!(kinds(&codex).contains(&(kind, false)), "{kind:?}");
            assert!(detail(&codex, kind).contains("可写入"), "{codex:?}");
        }
        assert_eq!(
            resolve(&Route::default(), &writable, &roots).unwrap(),
            Destination::Unavailable
        );

        c.set_route(
            "codex",
            &Route {
                kind: RouteKind::Custom,
                custom_path: workspace.clone(),
                ..Default::default()
            },
        );
        let custom = status("codex", &c, &host(Some(true), Some(&f.cli), None));
        assert_eq!(custom.effective, "不可用");
        assert!(custom.message.contains("可写入"), "{custom:?}");
    }
}
