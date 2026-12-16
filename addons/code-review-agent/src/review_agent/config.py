"""Configuration: one TOML file describes auth, budget, projects and sandboxes."""

from __future__ import annotations

import os
import re
import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

PROJECT_NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,39}$")
AUTH_MODES = ("api_key", "subscription")
EFFORTS = ("low", "medium", "high", "xhigh", "max")
SANDBOX_BACKENDS = ("docker", "local")
AGENT_WRITES = ("pending", "auto", "off")
PUBLISHERS = ("file", "github")


class ConfigError(ValueError):
    """The configuration file is missing, malformed or inconsistent."""


@dataclass(frozen=True)
class AuthConfig:
    # "api_key": an API key from the Claude Console organization linked to a
    # Max / Ultra / Team plan, so runs draw from the plan's monthly API credits.
    # "subscription": the signed-in plan (claude login or a token from
    # `claude setup-token`), so runs draw from the plan's usage limits.
    mode: str = "api_key"
    api_key_env: str = "ANTHROPIC_API_KEY"
    oauth_token_env: str = "CLAUDE_CODE_OAUTH_TOKEN"


@dataclass(frozen=True)
class ModelConfig:
    name: str = "claude-opus-5-5"
    effort: str = "high"
    subagent_model: str = "inherit"
    max_turns: int = 150
    max_concurrent_subagents: int = 4


@dataclass(frozen=True)
class BudgetConfig:
    monthly_usd: float = 100.0
    cycle_anchor_day: int = 1
    per_round_usd: float = 5.0
    reserve_usd: float = 0.0
    min_round_usd: float = 0.5


@dataclass(frozen=True)
class MemoryConfig:
    agent_writes: str = "pending"
    inject_limit: int = 12


@dataclass(frozen=True)
class ReviewConfig:
    resume_sessions: bool = True
    max_rounds: int = 10
    publish: tuple[str, ...] = ("file",)
    trigger_command: str = "/review"
    max_files_in_prompt: int = 300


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
    allow_exec: bool = True
    run_as_host_user: bool = True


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


@dataclass(frozen=True)
class IntegrationConfig:
    name: str
    projects: tuple[str, ...]
    compose_file: str
    test_service: str
    timeout_s: int = 3600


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

    auth = _build(AuthConfig, section("auth"), "auth")
    if auth.mode not in AUTH_MODES:
        raise ConfigError(f"auth.mode must be one of {AUTH_MODES}")

    model = _build(ModelConfig, section("model"), "model")
    if model.effort not in EFFORTS:
        raise ConfigError(f"model.effort must be one of {EFFORTS}")

    budget = _build(BudgetConfig, section("budget"), "budget")
    if not 1 <= budget.cycle_anchor_day <= 28:
        raise ConfigError("budget.cycle_anchor_day must be between 1 and 28")
    if budget.monthly_usd <= 0 or budget.per_round_usd <= 0:
        raise ConfigError("budget.monthly_usd and budget.per_round_usd must be positive")

    memory = _build(MemoryConfig, section("memory"), "memory")
    if memory.agent_writes not in AGENT_WRITES:
        raise ConfigError(f"memory.agent_writes must be one of {AGENT_WRITES}")

    review_raw = dict(section("review"))
    if "publish" in review_raw:
        review_raw["publish"] = tuple(review_raw["publish"])
    review = _build(ReviewConfig, review_raw, "review")
    unknown = set(review.publish) - set(PUBLISHERS)
    if unknown:
        raise ConfigError(f"review.publish has unknown publishers {sorted(unknown)}")

    sandbox = _build(SandboxConfig, section("sandbox"), "sandbox")
    if sandbox.backend not in SANDBOX_BACKENDS:
        raise ConfigError(f"sandbox.backend must be one of {SANDBOX_BACKENDS}")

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
        if "setup" in body:
            body["setup"] = tuple(body["setup"])
        projects[name] = _build(ProjectConfig, {"name": name, **body}, f"projects.{name}")
        if sandbox.backend == "docker" and not (projects[name].image or projects[name].dockerfile):
            raise ConfigError(f"[projects.{name}] needs image or dockerfile for the docker sandbox")

    integrations: dict[str, IntegrationConfig] = {}
    for name, body in section("integrations").items():
        body = dict(body)
        body["projects"] = tuple(body.get("projects", ()))
        missing = [p for p in body["projects"] if p not in projects]
        if missing:
            raise ConfigError(f"[integrations.{name}] names unknown projects {missing}")
        body["compose_file"] = str(_resolve_path(body.get("compose_file", ""), base_dir))
        integrations[name] = _build(IntegrationConfig, {"name": name, **body}, f"integrations.{name}")

    state_dir = _resolve_path(raw.get("state_dir", "~/.review-agent"), base_dir)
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
    )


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


def _resolve_repo(value: str, base_dir: Path) -> str:
    # URLs (scheme:// or scp-like user@host:path) stay as written; anything
    # else is a local path resolved against the config file's directory.
    if "://" in value or re.match(r"^[\w.-]+@[\w.-]+:", value):
        return value
    return str(_resolve_path(value, base_dir))
