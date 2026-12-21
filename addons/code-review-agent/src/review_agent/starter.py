"""The first configuration, written by `review-agent init` (the macOS app runs it on first launch)."""

from __future__ import annotations

from pathlib import Path

STARTER = """\
# Review agent configuration. Every option is described in the README of
# addons/code-review-agent; relative paths resolve against this file.
state_dir = "~/.code-review-agent"  # with claude/ and codex/, the reviewers' own homes

[auth]
# subscription: your plan, signed in from Settings (review-agent claude-login;
#               your own use).
# api_key: a Claude Console key, in the variable named by api_key_env or
#          printed by api_key_command (for example from the Keychain).
# gateway: both reviewers through a model gateway of yours, for example
#          gateway_url = "http://127.0.0.1:3425", with [model] name and
#          [codex] model set to the gateway's model ids (or [codex] models
#          for several reviewers through Codex).
mode = "subscription"

[budget]
monthly_usd = 100.0
per_round_usd = 4.0

[review]
engines = ["claude"]          # add "codex" for a second reviewer (sign it in from Settings)
language = "{language}"
publish = ["file"]            # add "github" to post each round on the PR with gh

[sandbox]
# docker: builds and tests run in containers without network (Docker Desktop).
# local: they run in the PR checkouts on this computer; trusted repositories only.
backend = "docker"

# One section per repository to review, for example:
# [projects.api]
# repo = "git@github.com:example-org/api.git"
# github = "example-org/api"
# image = "python:3.13"
# steps = {{ build = "python -m compileall -q .", test = "python -m pytest -q" }}
"""


def write_starter(path: Path, *, language: str = "English") -> bool:
    """Write the starter config unless the file exists; True if written."""
    if path.exists():
        return False
    if not language.replace(" ", "").replace("-", "").isalnum():
        raise ValueError("language must be a plain name such as English or Chinese")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(STARTER.format(language=language), encoding="utf-8")
    return True
