"""Configuration: one TOML file describes auth, budget, projects and sandboxes."""

from __future__ import annotations

import os
import re
import tomllib
from dataclasses import dataclass, field, replace
from datetime import date, datetime
from pathlib import Path
from typing import Any

from .rules import load_rules

PROJECT_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,39}$")
AUTH_MODES = ("api_key", "subscription", "gateway")
DEFAULT_STATE_DIR = "~/.code-review-agent"
EFFORTS = ("low", "medium", "high", "xhigh", "max")
SANDBOX_BACKENDS = ("docker", "local")
AGENT_WRITES = ("pending", "auto", "off")
PUBLISHERS = ("file", "github", "mcode")
# Claude is the lead: it runs the sandbox tools, answers operator messages
# and merges the reports. Codex is an optional second, independent reviewer.
ENGINES = ("claude", "codex")
SEVERITIES = ("blocker", "major", "minor", "nit")
SERVICE_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$")   # a Docker Compose service
# A requirement id. It also names a file in the knowledge repository, so no
# slashes or leading dots.
REQUIREMENT_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
NOTIFY_FORMATS = ("im", "json")
# What a notification can be about: a completed round, any other handled
# event (feedback, linking, a stored comment), or a skipped, deferred or
# failed event.
NOTIFY_KINDS = ("round", "done", "skipped", "deferred", "failed")
# Variables the local sandbox passes through from the agent's own
# environment, so host toolchains keep working. Everything else, credentials
# included, is left out; add names with sandbox.env_passthrough.
LOCAL_ENV_PASSTHROUGH = (
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE", "TERM", "TZ", "TMPDIR",
    "JAVA_HOME", "GOPATH", "GOROOT", "GOCACHE", "GOMODCACHE", "CARGO_HOME", "RUSTUP_HOME", "NVM_DIR",
    "PNPM_HOME", "VOLTA_HOME", "PYENV_ROOT", "SDKMAN_DIR", "ANDROID_HOME", "ANDROID_SDK_ROOT", "DEVELOPER_DIR",
    "SSL_CERT_FILE", "SSL_CERT_DIR", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy",
    "no_proxy",
)


class ConfigError(ValueError):
    """The configuration file is missing, malformed or inconsistent."""


@dataclass(frozen=True)
class AuthConfig:
    # "api_key": an API key from the Claude Console organization linked to a
    # Max / Ultra / Team plan, so runs draw from the plan's monthly API credits.
    # "subscription": the signed-in plan (claude login or a token from
    # `claude setup-token`), so runs draw from the plan's usage limits.
    # "gateway": both reviewers go through a model gateway of yours at
    # gateway_url (Anthropic Messages for Claude, OpenAI Responses at /v1 for
    # Codex), for example a local service; no Claude or OpenAI sign-in.
    mode: str = "api_key"
    api_key_env: str = "ANTHROPIC_API_KEY"
    # Optional argv that prints the key, used when api_key_env is unset; for
    # example the macOS Keychain: ["security", "find-generic-password",
    # "-s", "review-agent", "-w"]. Keeps the key out of shell profiles and
    # launchd plists.
    api_key_command: tuple[str, ...] = ()
    oauth_token_env: str = "CLAUDE_CODE_OAUTH_TOKEN"
    # Gateway mode: the gateway's base URL, without /v1, and its key, if it
    # wants one, from gateway_key_env or printed by gateway_key_command.
    gateway_url: str = ""
    gateway_key_env: str = "REVIEW_AGENT_GATEWAY_KEY"
    gateway_key_command: tuple[str, ...] = ()


@dataclass(frozen=True)
class ModelConfig:
    name: str = "claude-opus-5-5"
    # Claude Code's home for reviews (CLAUDE_CONFIG_DIR): its sign-in and
    # session transcripts. Separate from your own ~/.claude. Empty:
    # <state_dir>/claude. In subscription mode without a token, sign in with
    # `review-agent claude-login`.
    home: str = ""
    effort: str = "high"
    subagent_model: str = "inherit"
    max_turns: int = 150
    max_concurrent_subagents: int = 4


@dataclass(frozen=True)
class BudgetConfig:
    monthly_usd: float = 100.0
    cycle_anchor_day: int = 1
    # 0: no cap per round; a round may use what is left of the month.
    per_round_usd: float = 5.0
    reserve_usd: float = 0.0
    min_round_usd: float = 0.5
    # Only local metering is supported.
    source: str = "ledger"


@dataclass(frozen=True)
class MemoryConfig:
    agent_writes: str = "pending"
    inject_limit: int = 12


@dataclass(frozen=True)
class ReviewConfig:
    resume_sessions: bool = True
    max_rounds: int = 20
    publish: tuple[str, ...] = ("file",)
    trigger_command: str = "/review"
    max_files_in_prompt: int = 300
    # Ask Claude once more for the changed files no reviewer opened.
    catch_up: bool = True
    # Look up the code each finding quotes; one without a quote that is really
    # there goes back to its reviewer once and is then lowered (evidence.py).
    check_evidence: bool = True
    # A change with more files than this (or more than groups.OVER_LINES
    # lines) is split into groups of at most group_files files; 0 never splits.
    group_over_files: int = 50
    group_files: int = 20
    # Your own rules by path (rules.py). Empty: "rules" beside the config file.
    rules_dir: str = ""
    engines: tuple[str, ...] = ("claude",)
    # Language of everything the reviewers write (summary, findings, replies).
    language: str = "English"


@dataclass(frozen=True)
class CodexConfig:
    # Empty: Codex's default model for the signed-in account. Through a
    # gateway, the gateway's model id, such as "openai/gpt-6.3-astra".
    model: str = ""
    # Several models, each a reviewer of its own through Codex, such as
    # ["vendor/model-a", "vendor/model-b"] through a gateway. Each gets its own
    # thread per PR and is named after its model (reviewer_names). Empty: one
    # reviewer, "codex", with `model`.
    models: tuple[str, ...] = ()
    effort: str = "high"
    # Empty: the runtime installed with the openai-codex package.
    codex_bin: str = ""
    # Codex's home for reviews (CODEX_HOME): its sign-in, settings and review
    # threads. Separate from your own ~/.codex, so your MCP servers, skills,
    # hooks and global AGENTS.md do not reach reviews of untrusted code.
    # Empty: <state_dir>/codex. Sign in with `review-agent codex-login`.
    home: str = ""
    timeout_s: int = 1800
    # Prices per million tokens, to estimate API-key spend in the credit
    # ledger. Leave at 0 when Codex runs on a ChatGPT plan.
    input_usd_per_mtok: float = 0.0
    cached_input_usd_per_mtok: float = 0.0
    output_usd_per_mtok: float = 0.0


@dataclass(frozen=True)
class VerifyConfig:
    # After the panel, each new finding of these severities is checked on its
    # own, in a fresh session that tries to reproduce it (see verify.py).
    enabled: bool = True
    # Models that check every finding of the panel through Codex instead, each
    # in a fresh session, and then debate the contested ones with the
    # reviewers (panel.py). They only read; what they leave of the severities
    # below is still checked one at a time by running it.
    models: tuple[str, ...] = ()
    severities: tuple[str, ...] = ("blocker", "major")
    max_findings: int = 6
    # Share of the round's budget kept back for these checks.
    share: float = 0.35
    # The most one check may spend; 0: only the share limits it.
    max_usd: float = 2.0


@dataclass(frozen=True)
class KnowledgeConfig:
    # Earlier PRs (same files) and requirement siblings shown to reviewers.
    earlier_prs: int = 5
    # Optional directory that receives the Markdown knowledge base (projects,
    # requirements, PRs) after every round, for people and coding agents.
    export_dir: str = ""
    # Optional git repository that holds the team's curated knowledge
    # (conventions, decisions, contracts, known false positives) as Markdown.
    # Its content is imported as trusted memory; what reviews and people
    # learn is proposed back to it as a pull request (see knowledge_repo.py).
    repo: str = ""
    branch: str = "main"
    # owner/name on GitHub, to open the proposal PRs with gh; empty: push the
    # proposal branch only.
    github: str = ""
    sync_interval_min: int = 10
    auto_propose: bool = True


@dataclass(frozen=True)
class SandboxConfig:
    backend: str = "docker"
    docker_bin: str = "docker"
    cpus: str = "2"
    memory: str = "4g"
    pids_limit: int = 1024
    network: str = "none"
    setup_network: str = "bridge"
    timeout_s: int = 1800
    output_tail_chars: int = 12000
    # sandbox_exec lets the model run commands of its choosing. On by default
    # in Docker; off by default on the local backend, where a command runs on
    # this machine as you.
    allow_exec: bool | None = None
    run_as_host_user: bool = True
    # Local backend only: extra variable names to pass through to commands.
    env_passthrough: tuple[str, ...] = ()

    @property
    def exec_allowed(self) -> bool:
        return self.backend == "docker" if self.allow_exec is None else self.allow_exec


@dataclass(frozen=True)
class NotifyConfig:
    # argv of your own send-to-IM command. After an event is handled, the
    # message is written to its stdin; "{reply_to}" in an argument is
    # replaced by the event's reply_to (or default_reply_to). Empty: no push.
    command: tuple[str, ...] = ()
    format: str = "im"
    on: tuple[str, ...] = ("round", "failed", "deferred")
    # Also push results of `emit` calls that waited for them (their caller
    # already has the result on stdout).
    foreground: bool = False
    default_reply_to: str = ""
    max_findings: int = 5
    max_chars: int = 1800
    timeout_s: int = 30


@dataclass(frozen=True)
class ProjectConfig:
    name: str
    repo: str
    default_branch: str = "main"
    github: str | None = None
    fetch_pr_refs: bool = True
    image: str | None = None
    dockerfile: str | None = None
    setup: tuple[str, ...] = ()
    steps: dict[str, str] = field(default_factory=dict)
    cache_volumes: dict[str, str] = field(default_factory=dict)
    env: dict[str, str] = field(default_factory=dict)
    review_notes: str = ""
    # Projects checked out at their default branch beside every PR of this
    # one, so reviewers can read the other side of its contracts.
    related: tuple[str, ...] = ()
    # The ref a PR's head is fetched from; {pr} is its number. GitHub-like
    # hosts: refs/pull/{pr}/head. MCode: refs/pull-requests/{pr}/from.
    pr_ref: str = "refs/pull/{pr}/head"
    # Language of this project's reviews; empty: review.language.
    language: str = ""
    # <project>/<repo> on MCode, the code host Tusk Server watches; set for
    # the projects made from [mcode] (see mcode.py).
    mcode: str | None = None


@dataclass(frozen=True)
class McodeConfig:
    # Repositories on MCode whose PRs may be reviewed, as <project>/<repo>
    # glob patterns, such as "sec/*" or "*/*". Empty: no MCode reviews. A PR
    # event names its repository with {"project": "mcode", "repo": ...}; the
    # agent makes a project for each repository the first time.
    repos: tuple[str, ...] = ()
    # Where a repository is cloned from; {repo} is <project>/<repo>, such as
    # "ssh://git@git.example.com/{repo}.git". Needed with repos.
    git_url: str = ""
    # Tusk Server's MCode command (view, list, post, comment, approve,
    # resolve), signed in as you. Posting through it speaks for you on the PR.
    tool: str = "~/Library/Application Support/Tusk Server/bin/tusk-mcode"
    language: str = "简体中文"
    # At most this many line comments per round, blockers first.
    max_comments: int = 10
    # Lowest severity posted as a line comment; lower ones stay in the report.
    min_severity: str = "minor"
    # On someone else's PR that lists you as a reviewer: comment 通过 and
    # approve when the round leaves no blocker or major finding open.
    approve: bool = True
    # Added to every MCode project's review notes.
    review_notes: str = ""
    # pr.fix (the AI review's issues on your own PR): the fix turn may run
    # commands of its choosing in the fix checkout (sandbox_exec), on this
    # computer as you with the local backend, to test its change. The code is
    # your own PR's; set false to fix without running anything.
    fix_exec: bool = True
    # The author and committer of pr.fix commits, as "Name <email>". Empty:
    # git's own configuration (user.name, user.email) is used; without one,
    # the fix is not committed.
    git_author: str = ""
    timeout_s: int = 300


@dataclass(frozen=True)
class IntegrationConfig:
    name: str
    projects: tuple[str, ...]
    compose_file: str
    test_service: str
    timeout_s: int = 3600
    # A long-running service of the compose file in which reviewers run their
    # own commands against the started environment (integration_exec), for
    # example to reproduce a bug with a request. Empty: no such commands.
    probe_service: str = ""


@dataclass(frozen=True)
class MeterConfig:
    # [meters."<model glob>"], such as [meters."catpaw-cli/*"]: how a task's
    # use of the matching models is priced and shown. The first rule whose
    # glob matches the model applies (see meter.py).
    # USD per million tokens. All 0: Claude keeps its own reported cost.
    input_usd_per_mtok: float = 0.0
    cached_input_usd_per_mtok: float = 0.0
    # 0: priced like input.
    cache_write_usd_per_mtok: float = 0.0
    output_usd_per_mtok: float = 0.0
    # Also show the amount in this unit, such as a gateway's quota ("额度"),
    # at per_usd units for each USD. Empty: USD only.
    unit: str = ""
    per_usd: float = 0.0
    # What results show: cost (USD), units, or both.
    show: str = "both"
    # Count this model's USD against budget.monthly_usd. Turn it off for a
    # model paid from another quota.
    budget: bool = True


@dataclass(frozen=True)
class DesktopConfig:
    # When the Agent SDK has no budget left for a Claude step, run that step
    # in a Claude desktop Code session instead, created and driven through
    # Muster's dispatch grant (muster rpc agent_dispatch). The session uses
    # the desktop app's own Claude sign-in, so it costs nothing against
    # budget.monthly_usd. Off: such steps wait for the next billing cycle.
    enabled: bool = False
    # The Muster command line, and the dispatch grant the Mac's owner gave
    # this service, whose roots must hold state_dir/workspaces.
    muster: str = "/Applications/Muster.app/Contents/Helpers/muster"
    grant: str = "review-agent"
    # The sessions' folder. Muster never adds a folder to the Claude app, so
    # it must be the main folder of one of the app's environments. Empty:
    # state_dir/workspaces, which holds every task's workspace.
    directory: str = ""
    # The new session's model and effort as the app's picker names them,
    # such as "Opus 5.5" and "High". Empty keeps the app's current choice.
    model: str = ""
    effort: str = ""
    # False: the Agent SDK, and the desktop only when the budget or the
    # gateway's spend cap is used up. True: run every Claude step in the
    # task's desktop session, whatever budget is left, except the checks of single findings (verify): each needs a fresh
    # session, so they stay on the Agent SDK while it can pay for them.
    always: bool = False
    # Also use a desktop session when less than this is left for a task
    # (USD). 0: only once the month's budget is spent.
    min_allowance_usd: float = 0.0
    # Where Claude Code keeps the desktop app's session records. Each turn's
    # tool calls, opened files and tokens are copied from there.
    transcripts: str = "~/.claude/projects"
    # The app's own list of its Code sessions, only read: which sessions of
    # closed PRs are not archived yet.
    app_sessions: str = "~/Library/Application Support/Claude/claude-code-sessions"
    # A desktop turn that has not finished after this long is interrupted and
    # fails the step.
    turn_timeout_s: int = 3600
    poll_s: float = 10.0
    # Muster refuses, before sending anything, while the Claude window holds
    # a draft or a dialog or is otherwise busy. Ask again every busy_retry_s
    # for up to busy_wait_s, then fail the step. 0: fail at once.
    busy_wait_s: int = 1800
    busy_retry_s: float = 60.0
    # A task's session that was archived is taken out of the archive, which the
    # app does within seconds; after this long the step opens a new session.
    unarchive_wait_s: int = 60


@dataclass(frozen=True)
class ScheduleConfig:
    """When the app does its housekeeping (maintenance.py), in local time.

    Each entry is "HH:MM" for every day or "YYYY-MM-DD HH:MM" for once.
    """

    # Close the reviews of merged and declined PRs and remove their checkouts.
    close_prs: tuple[str, ...] = ()
    # The model that then decides which desktop sessions of closed PRs to
    # archive, such as "catpaw-cli/gemini-4-neon". It runs on the Codex SDK
    # like codex.models, never on Claude. Muster archives them in the Claude
    # app. Empty: they are only listed in closed-sessions.json.
    archive_model: str = ""
    # Merge and archive memories, one step of the lead reviewer.
    tidy_memory: tuple[str, ...] = ()


def slot_time(entry: str) -> tuple[date | None, int, int]:
    """A schedule entry's day (None: every day), hour and minute."""
    if re.fullmatch(r"\d{2}:\d{2}", entry):
        at = datetime.strptime(entry, "%H:%M")
        return None, at.hour, at.minute
    at = datetime.strptime(entry, "%Y-%m-%d %H:%M")
    return at.date(), at.hour, at.minute


@dataclass(frozen=True)
class Config:
    path: Path | None
    state_dir: Path
    auth: AuthConfig
    model: ModelConfig
    budget: BudgetConfig
    memory: MemoryConfig
    review: ReviewConfig
    sandbox: SandboxConfig
    projects: dict[str, ProjectConfig]
    integrations: dict[str, IntegrationConfig]
    notify: NotifyConfig = field(default_factory=NotifyConfig)
    codex: CodexConfig = field(default_factory=CodexConfig)
    knowledge: KnowledgeConfig = field(default_factory=KnowledgeConfig)
    verify: VerifyConfig = field(default_factory=VerifyConfig)
    mcode: McodeConfig = field(default_factory=McodeConfig)
    meters: dict[str, MeterConfig] = field(default_factory=dict)
    desktop: DesktopConfig = field(default_factory=DesktopConfig)
    schedule: ScheduleConfig = field(default_factory=ScheduleConfig)

    def project(self, name: str) -> ProjectConfig:
        try:
            return self.projects[name]
        except KeyError:
            raise ConfigError(f"unknown project {name!r}; configured: {sorted(self.projects)}") from None


def default_config_path() -> Path:
    return Path(os.environ.get("REVIEW_AGENT_CONFIG", "review-agent.toml"))


def load_config(path: str | os.PathLike[str] | None = None) -> Config:
    cfg_path = Path(path) if path else default_config_path()
    if not cfg_path.is_file():
        raise ConfigError(f"config file not found: {cfg_path}")
    with cfg_path.open("rb") as fh:
        try:
            raw = tomllib.load(fh)
        except tomllib.TOMLDecodeError as exc:
            raise ConfigError(f"{cfg_path}: {exc}") from exc
    return parse_config(raw, base_dir=cfg_path.resolve().parent, path=cfg_path.resolve())


def parse_config(raw: dict[str, Any], *, base_dir: Path, path: Path | None = None) -> Config:
    def section(name: str) -> dict[str, Any]:
        value = raw.get(name, {})
        if not isinstance(value, dict):
            raise ConfigError(f"[{name}] must be a table")
        return value

    auth = _build(AuthConfig, _tuples(section("auth"), "api_key_command", "gateway_key_command"), "auth")
    auth = replace(auth, api_key_command=_resolve_argv(auth.api_key_command, base_dir),
                   gateway_key_command=_resolve_argv(auth.gateway_key_command, base_dir),
                   gateway_url=auth.gateway_url.strip().rstrip("/"))
    if auth.mode not in AUTH_MODES:
        raise ConfigError(f"auth.mode must be one of {AUTH_MODES}")
    if auth.mode == "gateway" and not re.match(r"^https?://[^/\s]+(/\S*)?$", auth.gateway_url):
        raise ConfigError("auth.mode gateway needs auth.gateway_url, such as \"http://127.0.0.1:8080\"")

    if auth.mode == "gateway":
        from urllib.parse import urlsplit

        try:
            target = urlsplit(auth.gateway_url)
            if target.port == 3425 and (target.hostname or "").rstrip(".") in ("127.0.0.1", "localhost", "::1"):
                raise ConfigError("Retired local gateway. Configure a new gateway_url before resuming")
        except ValueError as error:
            raise ConfigError("Invalid or retired gateway_url") from error

    model = _build(ModelConfig, section("model"), "model")
    if model.effort not in EFFORTS:
        raise ConfigError(f"model.effort must be one of {EFFORTS}")

    budget = _build(BudgetConfig, section("budget"), "budget")
    if budget.source != "ledger":
        raise ConfigError("Use budget.source = ledger and verify the remaining local budget before resuming")
    if not 1 <= budget.cycle_anchor_day <= 28:
        raise ConfigError("budget.cycle_anchor_day must be between 1 and 28")
    if budget.monthly_usd <= 0 or budget.per_round_usd < 0:
        raise ConfigError("budget.monthly_usd must be positive and budget.per_round_usd not negative "
                          "(0 for no cap per round)")

    memory = _build(MemoryConfig, section("memory"), "memory")
    if memory.agent_writes not in AGENT_WRITES:
        raise ConfigError(f"memory.agent_writes must be one of {AGENT_WRITES}")

    review = _build(ReviewConfig, _tuples(section("review"), "publish", "engines"), "review")
    unknown = set(review.publish) - set(PUBLISHERS)
    if unknown:
        raise ConfigError(f"review.publish has unknown publishers {sorted(unknown)}")
    if "claude" not in review.engines or not set(review.engines) <= set(ENGINES):
        raise ConfigError(f"review.engines must include claude and only name {ENGINES}")
    if review.group_over_files < 0 or review.group_files < 1:
        raise ConfigError("review.group_over_files must be at least 0 and review.group_files at least 1")
    rules_dir = _resolve_path(review.rules_dir or "rules", base_dir)
    if review.rules_dir and not rules_dir.is_dir():
        raise ConfigError(f"review.rules_dir {rules_dir} is not a directory")
    review = replace(review, rules_dir=str(rules_dir))
    try:
        load_rules(rules_dir)
    except (OSError, ValueError) as exc:
        raise ConfigError(f"review.rules_dir: {exc}") from exc

    codex = _build(CodexConfig, _tuples(section("codex"), "models"), "codex")
    if len(set(codex.models)) != len(codex.models) or any(not m.strip() for m in codex.models):
        raise ConfigError("codex.models must name each model once")
    if codex.effort not in EFFORTS:
        raise ConfigError(f"codex.effort must be one of {EFFORTS}")
    if codex.codex_bin:
        codex = replace(codex, codex_bin=str(_resolve_path(codex.codex_bin, base_dir)))
    knowledge = _build(KnowledgeConfig, section("knowledge"), "knowledge")
    if knowledge.export_dir:
        knowledge = replace(knowledge, export_dir=str(_resolve_path(knowledge.export_dir, base_dir)))
    if knowledge.repo:
        knowledge = replace(knowledge, repo=_resolve_repo(knowledge.repo, base_dir))
    if knowledge.github and not re.match(r"^[\w.-]+/[\w.-]+$", knowledge.github):
        raise ConfigError("knowledge.github must be owner/name")
    if knowledge.sync_interval_min < 1:
        raise ConfigError("knowledge.sync_interval_min must be at least 1")

    verify = _build(VerifyConfig, _tuples(section("verify"), "severities", "models"), "verify")
    if not set(verify.severities) <= set(SEVERITIES):
        raise ConfigError(f"verify.severities must name only {SEVERITIES}")
    if not 0 <= verify.share <= 0.8 or verify.max_findings < 0:
        raise ConfigError("verify.share must be between 0 and 0.8 and verify.max_findings at least 0")
    if verify.max_usd < 0:
        raise ConfigError("verify.max_usd must be at least 0 (0: no cap per check)")
    if verify.models:
        named = (*(codex.models or (codex.model,)), *verify.models)
        if len(set(named)) != len(named) or any(not m.strip() for m in verify.models):
            raise ConfigError("verify.models must name each model once, and none that reviews")
        if "codex" not in review.engines:
            raise ConfigError("verify.models run through Codex and need it in review.engines")

    sandbox = _build(SandboxConfig, _tuples(section("sandbox"), "env_passthrough"), "sandbox")
    if sandbox.backend not in SANDBOX_BACKENDS:
        raise ConfigError(f"sandbox.backend must be one of {SANDBOX_BACKENDS}")
    secrets = {auth.api_key_env, auth.oauth_token_env, auth.gateway_key_env, "ANTHROPIC_API_KEY",
               "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"}
    leaked = sorted(secrets & set(sandbox.env_passthrough))
    if leaked:
        raise ConfigError(f"sandbox.env_passthrough must not pass credentials to PR code: {leaked}")

    notify = _build(NotifyConfig, _tuples(section("notify"), "command", "on"), "notify")
    if notify.format not in NOTIFY_FORMATS:
        raise ConfigError(f"notify.format must be one of {NOTIFY_FORMATS}")
    unknown_kinds = set(notify.on) - set(NOTIFY_KINDS)
    if unknown_kinds:
        raise ConfigError(f"notify.on has unknown kinds {sorted(unknown_kinds)}; known: {NOTIFY_KINDS}")
    if notify.command and not all(isinstance(a, str) and a for a in notify.command):
        raise ConfigError("notify.command must be a list of non-empty strings (argv, not a shell line)")
    notify = replace(notify, command=_resolve_argv(notify.command, base_dir))

    projects: dict[str, ProjectConfig] = {}
    for name, body in section("projects").items():
        if not PROJECT_NAME.match(name):
            raise ConfigError(f"project name {name!r} must match {PROJECT_NAME.pattern}")
        if not isinstance(body, dict) or "repo" not in body:
            raise ConfigError(f"[projects.{name}] needs a repo")
        body = dict(body)
        body["repo"] = _resolve_repo(body["repo"], base_dir)
        if body.get("dockerfile"):
            body["dockerfile"] = str(_resolve_path(body["dockerfile"], base_dir))
        body = _tuples(body, "setup", "related")
        projects[name] = _build(ProjectConfig, {"name": name, **body}, f"projects.{name}")
        if sandbox.backend == "docker" and not (projects[name].image or projects[name].dockerfile):
            raise ConfigError(f"[projects.{name}] needs image or dockerfile for the docker sandbox")

    for name, project in projects.items():
        unknown_related = [r for r in project.related if r not in projects or r == name]
        if unknown_related:
            raise ConfigError(f"[projects.{name}] related names unknown projects {unknown_related}")

    integrations: dict[str, IntegrationConfig] = {}
    if section("integrations") and sandbox.backend != "docker":
        raise ConfigError("[integrations] profiles run with Docker Compose and need sandbox.backend = \"docker\"")
    for name, body in section("integrations").items():
        body = dict(body)
        body["projects"] = tuple(body.get("projects", ()))
        missing = [p for p in body["projects"] if p not in projects]
        if missing:
            raise ConfigError(f"[integrations.{name}] names unknown projects {missing}")
        body["compose_file"] = str(_resolve_path(body.get("compose_file", ""), base_dir))
        profile = _build(IntegrationConfig, {"name": name, **body}, f"integrations.{name}")
        if profile.probe_service and (profile.probe_service == profile.test_service
                                      or not SERVICE_NAME.match(profile.probe_service)):
            raise ConfigError(f"[integrations.{name}] probe_service must be another service of the compose file")
        integrations[name] = profile

    mcode = _build(McodeConfig, _tuples(section("mcode"), "repos"), "mcode")
    if mcode.min_severity not in SEVERITIES or mcode.max_comments < 0:
        raise ConfigError(f"mcode.min_severity must be one of {SEVERITIES} and mcode.max_comments at least 0")
    if mcode.repos and "{repo}" not in mcode.git_url:
        raise ConfigError("[mcode] repos needs git_url with {repo}, such as \"ssh://git@git.example.com/{repo}.git\"")
    mcode = replace(mcode, tool=str(_resolve_path(mcode.tool, base_dir)))
    if "mcode" in review.publish and not mcode.repos:
        raise ConfigError("review.publish names mcode but [mcode] repos is empty")

    meters: dict[str, MeterConfig] = {}
    for pattern, body in section("meters").items():
        if not isinstance(body, dict):
            raise ConfigError(f"[meters.\"{pattern}\"] must be a table")
        meter = _build(MeterConfig, dict(body), f'meters."{pattern}"')
        if meter.show not in ("cost", "units", "both"):
            raise ConfigError(f'[meters."{pattern}"] show must be cost, units or both')
        if meter.unit and meter.per_usd <= 0:
            raise ConfigError(f'[meters."{pattern}"] unit needs per_usd above 0')
        if min(meter.input_usd_per_mtok, meter.cached_input_usd_per_mtok, meter.cache_write_usd_per_mtok,
               meter.output_usd_per_mtok) < 0:
            raise ConfigError(f'[meters."{pattern}"] prices cannot be negative')
        meters[pattern] = meter

    desktop = _build(DesktopConfig, section("desktop"), "desktop")
    if desktop.min_allowance_usd < 0 or desktop.turn_timeout_s <= 0 or desktop.poll_s <= 0:
        raise ConfigError("[desktop] min_allowance_usd cannot be negative; turn_timeout_s and poll_s must be positive")
    if desktop.busy_wait_s < 0 or desktop.busy_retry_s <= 0 or desktop.unarchive_wait_s < 0:
        raise ConfigError("[desktop] busy_wait_s and unarchive_wait_s cannot be negative; "
                          "busy_retry_s must be positive")
    if desktop.enabled and not desktop.grant:
        raise ConfigError("[desktop] enabled needs grant, the name of Muster's dispatch grant")
    schedule = _build(ScheduleConfig, _tuples(section("schedule"), "close_prs", "tidy_memory"), "schedule")
    if not isinstance(schedule.archive_model, str):
        raise ConfigError("[schedule] archive_model must be a model id")
    for entry in (*schedule.close_prs, *schedule.tidy_memory):
        try:
            slot_time(entry)
        except ValueError:
            raise ConfigError(f'[schedule] {entry!r} must be "HH:MM" or "YYYY-MM-DD HH:MM"') from None

    state_dir = _resolve_path(raw.get("state_dir", DEFAULT_STATE_DIR), base_dir)
    desktop = replace(desktop, transcripts=str(_resolve_path(desktop.transcripts, base_dir)),
                      muster=str(_resolve_path(desktop.muster, base_dir)),
                      app_sessions=str(_resolve_path(desktop.app_sessions, base_dir)),
                      directory=str(_resolve_path(desktop.directory, base_dir) if desktop.directory
                                    else state_dir / "workspaces"))
    model = replace(model, home=str(_resolve_path(model.home, base_dir) if model.home else state_dir / "claude"))
    codex = replace(codex, home=str(_resolve_path(codex.home, base_dir) if codex.home else state_dir / "codex"))
    return Config(
        path=path,
        state_dir=state_dir,
        auth=auth,
        model=model,
        budget=budget,
        memory=memory,
        review=review,
        sandbox=sandbox,
        projects=projects,
        integrations=integrations,
        notify=notify,
        codex=codex,
        knowledge=knowledge,
        verify=verify,
        mcode=mcode,
        meters=meters,
        desktop=desktop,
        schedule=schedule,
    )


def _tuples(values: dict[str, Any], *keys: str) -> dict[str, Any]:
    out = dict(values)
    for key in keys:
        if key in out:
            if not isinstance(out[key], (list, tuple)) or not all(isinstance(v, str) for v in out[key]):
                raise ConfigError(f"{key} must be a list of strings")
            out[key] = tuple(out[key])
    return out


def _build(cls: type, values: dict[str, Any], where: str):
    allowed = set(cls.__dataclass_fields__)
    unknown = set(values) - allowed
    if unknown:
        raise ConfigError(f"[{where}] has unknown keys {sorted(unknown)}")
    try:
        return cls(**values)
    except TypeError as exc:
        raise ConfigError(f"[{where}]: {exc}") from exc


def _resolve_path(value: str, base_dir: Path) -> Path:
    p = Path(os.path.expandvars(os.path.expanduser(str(value))))
    return p if p.is_absolute() else (base_dir / p).resolve()


def _resolve_argv(argv: tuple[str, ...], base_dir: Path) -> tuple[str, ...]:
    # A program given as a path (~/bin/send, ./send.sh) is resolved like other
    # paths; a bare name (security, curl) is looked up on PATH when it runs.
    if not argv or not isinstance(argv[0], str) or not (argv[0].startswith("~") or "/" in argv[0]):
        return argv
    return (str(_resolve_path(argv[0], base_dir)), *argv[1:])


def _resolve_repo(value: str, base_dir: Path) -> str:
    # URLs (scheme:// or scp-like user@host:path) stay as written; anything
    # else is a local path resolved against the config file's directory.
    if "://" in value or re.match(r"^[\w.-]+@[\w.-]+:", value):
        return value
    return str(_resolve_path(value, base_dir))


def reviewer_names(codex: CodexConfig) -> dict[str, str]:
    """The Codex-route reviewers by name: {"codex": model} for one, else a
    short name per model, its last path segment up to the first "-"
    ("vendor/gemini-4-neon" is "gemini"), or the whole segment when two
    would share a name."""
    return _short_names(codex.models) if codex.models else {"codex": codex.model}


def checker_names(codex: CodexConfig, verify: VerifyConfig) -> dict[str, str]:
    """The checkers by name (verify.models), named like the reviewers and
    apart from them."""
    if not verify.enabled or not verify.models:
        return {}
    names = _short_names((*codex.models, *verify.models))
    return {name: model for name, model in names.items() if model in verify.models}


def _short_names(models: tuple[str, ...]) -> dict[str, str]:
    segments = [m.rsplit("/", 1)[-1].lower() for m in models]
    shorts = [seg.split("-", 1)[0] or seg for seg in segments]
    names: dict[str, str] = {}
    for model, seg, short in zip(models, segments, shorts, strict=True):
        name = short if shorts.count(short) == 1 and short not in ("claude", "codex") else seg
        while name in names or name == "claude":
            name += "_"
        names[name] = model
    return names
