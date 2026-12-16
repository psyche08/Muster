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
"""

from __future__ import annotations

import os
import subprocess
from typing import MutableMapping

from .config import AuthConfig

_API_VARS = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
_PLAN_VARS = ("CLAUDE_CODE_OAUTH_TOKEN",)


class AuthError(RuntimeError):
    pass


def secret_env_names(cfg: AuthConfig) -> set[str]:
    """Environment variables that can hold Claude credentials."""
    return {cfg.api_key_env, cfg.oauth_token_env, *_API_VARS, *_PLAN_VARS}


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
    raise AuthError(f"unknown auth.mode {cfg.mode!r}")


def _run_key_command(argv: tuple[str, ...]) -> str:
    try:
        proc = subprocess.run(list(argv), capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise AuthError(f"auth.api_key_command could not run: {exc}") from exc
    if proc.returncode != 0:
        # stderr only: stdout could hold part of a key.
        raise AuthError(f"auth.api_key_command exited {proc.returncode}: {proc.stderr.strip()[-300:]}")
    return proc.stdout.strip()
