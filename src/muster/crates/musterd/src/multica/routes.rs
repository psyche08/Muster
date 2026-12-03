//! Per-provider runtime routes: the host inventory they are checked against
//! and the read-only projection Settings renders (ADR 0374). Validation and
//! the destination policy live in `muster_agent::native_runtime`.
use super::*;
use muster_agent::cli::runtime::catboss;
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
        .map(|provider| status(provider, c, &inventory(provider), catboss::port()))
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

fn choice(
    kind: RouteKind,
    title: impl Into<String>,
    available: bool,
    detail: impl Into<String>,
) -> v1::MulticaRouteChoice {
    v1::MulticaRouteChoice {
        kind: proto_kind(kind) as i32,
        title: title.into(),
        available,
        detail: detail.into(),
    }
}

fn status(
    provider: &str,
    c: &Config,
    inventory: &Inventory,
    port: Result<u16, muster_agent::Error>,
) -> v1::MulticaRouteStatus {
    let label = label(provider);
    let shown = |path: &Option<PathBuf>, missing: &str| {
        path.as_ref()
            .map_or_else(|| missing.to_owned(), |p| p.display().to_string())
    };
    let configured = c.route(provider);
    let route = configured.clone().unwrap_or_default();
    let auto = match native_runtime::route_destination(&Route::default(), inventory) {
        Ok(destination) => format!("当前：{}", describe(&destination, label)),
        Err(error) => error.to_string(),
    };
    let mut choices = vec![
        choice(
            RouteKind::Auto,
            "自动（桌面 App 优先，其次 CLI）",
            true,
            auto,
        ),
        choice(
            RouteKind::Desktop,
            format!("{label} 桌面 App（订阅账号）"),
            inventory.desktop == Some(true),
            match inventory.desktop {
                Some(true) => "已安装",
                Some(false) => "未安装",
                None => "无法读取应用清单",
            },
        ),
        choice(
            RouteKind::Cli,
            format!("{label} CLI（本机登录的账号）"),
            inventory.cli.is_some(),
            shown(&inventory.cli, "没有找到原生 CLI"),
        ),
    ];
    // Orca bundles no Codex CLI. Offer it only when its codex was found, or
    // when it is the stored choice and must stay visible.
    if provider == "codex" && (inventory.orca.is_some() || route.kind == RouteKind::Orca) {
        choices.push(choice(
            RouteKind::Orca,
            "Orca 的 codex CLI",
            inventory.orca.is_some(),
            match &inventory.orca {
                Some(path) => format!(
                    "{}（Orca 未内置 codex，这是它的终端会运行的独立 codex）",
                    path.display()
                ),
                None => "Orca 未安装，或没有找到独立的原生 codex".into(),
            },
        ));
    }
    choices.push(choice(
        RouteKind::Catboss,
        "CatBoss 网关",
        inventory.cli.is_some() && port.is_ok(),
        match (&inventory.cli, &port) {
            (None, _) => "没有找到原生 CLI".into(),
            (_, Err(error)) => error.to_string(),
            (Some(program), Ok(port)) => format!(
                "经本机 127.0.0.1:{port} 网关，使用独立的 CLI 配置；CLI：{}",
                program.display()
            ),
        },
    ));
    choices.push(choice(
        RouteKind::Custom,
        "自定义可执行文件",
        true,
        "本机原生可执行文件的绝对路径；不接受脚本或 Node 包装",
    ));
    let (effective, message) = match configured
        .as_ref()
        .map(|route| native_runtime::route_destination(route, inventory))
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
            "所选通道当前不可用；新任务会被拒绝，不会改走其他通道".into(),
        ),
        Some(Ok(destination @ Destination::Gateway { .. })) => (
            describe(&destination, label),
            port.err()
                .map(|error| error.to_string())
                .unwrap_or_default(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn host(desktop: Option<bool>, cli: Option<&str>, orca: Option<&str>) -> Inventory {
        Inventory {
            desktop,
            cli: cli.map(PathBuf::from),
            orca: orca.map(PathBuf::from),
        }
    }

    fn kinds(status: &v1::MulticaRouteStatus) -> Vec<(Kind, bool)> {
        status
            .choices
            .iter()
            .map(|c| (Kind::try_from(c.kind).unwrap(), c.available))
            .collect()
    }

    #[test]
    fn proto_kinds_map_one_to_one() {
        for kind in RouteKind::ALL {
            assert_eq!(route_kind(proto_kind(kind)), kind);
        }
    }

    #[test]
    fn an_unconfigured_provider_projects_the_automatic_route() {
        let c = Config::default();
        let codex = status(
            "codex",
            &c,
            &host(
                Some(true),
                Some("/bin/codex-fixture"),
                Some("/bin/orca-codex"),
            ),
            Ok(3425),
        );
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
        let claude = status("claude", &c, &host(Some(false), None, None), Ok(3425));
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
        let mut c = Config::default();
        c.set_route(
            "codex",
            &Route {
                kind: RouteKind::Catboss,
                catboss_model: "example/coding".into(),
                ..Default::default()
            },
        );
        let installed = host(Some(true), Some("/bin/codex-fixture"), None);
        let codex = status("codex", &c, &installed, Ok(3425));
        let route = codex.route.as_ref().unwrap();
        assert_eq!(route.kind, Kind::Catboss as i32);
        assert_eq!(route.catboss_model, "example/coding");
        assert_eq!(
            codex.effective,
            "CatBoss 模型 example/coding · CLI：/bin/codex-fixture"
        );
        assert!(codex.message.is_empty());
        // Orca was not found and is not the stored choice: it is hidden.
        assert!(!kinds(&codex).iter().any(|(kind, _)| *kind == Kind::Orca));
        let bad_port = status(
            "codex",
            &c,
            &installed,
            Err(muster_agent::Error::Invalid("fixture port".into())),
        );
        assert!(bad_port.message.contains("fixture port"), "{bad_port:?}");

        // An explicit route whose runtime disappeared refuses new tasks.
        c.set_route(
            "codex",
            &Route {
                kind: RouteKind::Orca,
                ..Default::default()
            },
        );
        let codex = status("codex", &c, &installed, Ok(3425));
        assert_eq!(codex.effective, "不可用");
        assert!(codex.message.contains("不会改走其他通道"));
        assert!(kinds(&codex).contains(&(Kind::Orca, false)));

        // A kind from a newer daemon is refused, never read as automatic.
        c.routes.insert(
            "claude".into(),
            RouteConfig {
                kind: "future-route".into(),
                ..Default::default()
            },
        );
        let claude = status("claude", &c, &installed, Ok(3425));
        assert_eq!(claude.effective, "不可用");
        assert!(claude.message.contains("无法识别"));
    }
}
