"""Choose which Claude account the agent's runs are billed to.

The Agent SDK runs the Claude Code binary, which resolves credentials from
its environment. An ANTHROPIC_API_KEY left in the environment silently wins
over a signed-in plan, and an OAuth token can shadow a key, so each mode
removes the other mode's variables from this process before the SDK starts
its child process.

* api_key: the key of the Claude Console organization linked to a Max,
  Ultra or Team plan. Usage is paid from that plan's monthly API credits
  first, then from purchased credits. The key comes from api_key_env, or
  from api_key_command (for example the macOS Keychain) when that is unset.
* subscription: the signed-in plan (`claude login`, or a token from
  `claude setup-token` in CLAUDE_CODE_OAUTH_TOKEN). Usage counts against the
  plan's usage limits. Only for your own use: Anthropic does not allow
  offering claude.ai login to other people's products.
* gateway: a model gateway of your own (for example a local CatBoss) at
  auth.gateway_url. Claude Code is pointed at it with ANTHROPIC_BASE_URL and
  Codex with a model provider of its own (codex_runner.gateway_overrides).
  Neither needs a Claude or OpenAI sign-in; the gateway's key, if it wants
  one, comes from gateway_key_env or gateway_key_command. Claude Code's
  nonessential traffic (telemetry, error reports, update checks) is turned
  off, so its requests go only to the gateway.
"""

from __future__ import annotations

import os
import subprocess
from typing import MutableMapping

from .config import AuthConfig

_API_VARS = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
_PLAN_VARS = ("CLAUDE_CODE_OAUTH_TOKEN",)
# Claude Code needs some credential to start; a gateway that takes no key
# ignores this one.
GATEWAY_PLACEHOLDER_KEY = "review-agent"


class AuthError(RuntimeError):
    pass


def secret_env_names(cfg: AuthConfig) -> set[str]:
    """Environment variables that can hold Claude credentials."""
    return {cfg.api_key_env, cfg.oauth_token_env, cfg.gateway_key_env, *_API_VARS, *_PLAN_VARS}


def prepare_auth(cfg: AuthConfig, environ: MutableMapping[str, str] | None = None) -> dict[str, str]:
    """Scrub conflicting credentials and return the env overrides for the SDK."""
    env = os.environ if environ is None else environ
    if cfg.mode == "api_key":
        key = env.get(cfg.api_key_env, "").strip()
        if not key and cfg.api_key_command:
            key = _run_key_command(cfg.api_key_command)
        if not key:
            raise AuthError(
                f"auth.mode is api_key but ${cfg.api_key_env} is empty. Create a key in the Claude Console "
                "organization linked to your plan, and export it in that variable or set auth.api_key_command."
            )
        for name in (*_PLAN_VARS, "ANTHROPIC_AUTH_TOKEN"):
            env.pop(name, None)
        return {"ANTHROPIC_API_KEY": key}
    if cfg.mode == "subscription":
        token = env.get(cfg.oauth_token_env, "").strip()
        for name in _API_VARS:
            env.pop(name, None)
        # Without a token, the Claude Code binary uses the credentials that
        # `claude login` stored for this user.
        return {"CLAUDE_CODE_OAUTH_TOKEN": token} if token else {}
    if cfg.mode == "gateway":
        # Nothing meant for Anthropic goes to the gateway.
        for name in (*_API_VARS, *_PLAN_VARS):
            env.pop(name, None)
        return {
            "ANTHROPIC_BASE_URL": cfg.gateway_url,
            "ANTHROPIC_AUTH_TOKEN": gateway_key(cfg, env) or GATEWAY_PLACEHOLDER_KEY,
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        }
    raise AuthError(f"unknown auth.mode {cfg.mode!r}")


def gateway_key(cfg: AuthConfig, environ: MutableMapping[str, str] | None = None) -> str:
    """The gateway's key: gateway_key_env, else gateway_key_command; empty if neither is set."""
    env = os.environ if environ is None else environ
    key = env.get(cfg.gateway_key_env, "").strip()
    if not key and cfg.gateway_key_command:
        key = _run_key_command(cfg.gateway_key_command, "auth.gateway_key_command")
    return key


def _run_key_command(argv: tuple[str, ...], option: str = "auth.api_key_command") -> str:
    try:
        proc = subprocess.run(list(argv), capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise AuthError(f"{option} could not run: {exc}") from exc
    if proc.returncode != 0:
        # stderr only: stdout could hold part of a key.
        raise AuthError(f"{option} exited {proc.returncode}: {proc.stderr.strip()[-300:]}")
    return proc.stdout.strip()
