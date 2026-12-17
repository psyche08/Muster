"""Point the Agent SDK at musterd's loopback gateway and nothing else.

The addon never reads an API key (ADR 0534 D3). `muster ax session` returns
a loopback endpoint and a short-lived token; musterd swaps the token for the
owner's real credential. The Agent SDK runs the Claude Code binary, which
resolves its endpoint and credentials from its environment (this process's
environment merged with options.env), and an inherited key, OAuth token,
custom header or cloud-provider switch could win over the session. So every
such variable is removed from this process before the SDK starts, and the
session is set explicitly in options.env.
"""

from __future__ import annotations

import os
from typing import MutableMapping

from .muster import AxSession

# Credentials, endpoints and model routes the Claude Code binary reads
# (compare muster-agent's catboss.rs, which clears the same set).
SCRUBBED_ENV = frozenset({
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_VERTEX_PROJECT_ID",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "ANTHROPIC_FOUNDRY_RESOURCE",
    "AWS_BEARER_TOKEN_BEDROCK",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    "CLAUDE_CODE_API_KEY_HELPER_TTL_MS",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "CODEX_API_KEY",
})
# Any variable with one of these prefixes is removed too: every ANTHROPIC_*
# setting, and every CLAUDE_CODE_USE_* / CLAUDE_CODE_SKIP_*_AUTH provider switch
# (Bedrock, Vertex, Foundry, gateways and the like).
SCRUBBED_PREFIXES = ("ANTHROPIC_", "CLAUDE_CODE_USE_", "CLAUDE_CODE_SKIP_")


def scrubbed_names(environ: MutableMapping[str, str] | None = None) -> list[str]:
    """The variables scrub_environment would remove, by name only."""
    env = os.environ if environ is None else environ
    return sorted(n for n in env if n in SCRUBBED_ENV or n.startswith(SCRUBBED_PREFIXES))


def scrub_environment(environ: MutableMapping[str, str] | None = None) -> list[str]:
    """Remove every credential and endpoint variable; return their names."""
    env = os.environ if environ is None else environ
    names = scrubbed_names(env)
    for name in names:
        env.pop(name, None)
    return names


def session_env(session: AxSession) -> dict[str, str]:
    """options.env for the Agent SDK: the loopback gateway, its token, and no extras."""
    return {
        "ANTHROPIC_BASE_URL": session.base_url,
        # Sent as x-api-key; the gateway accepts only a live session token there.
        "ANTHROPIC_API_KEY": session.token,
        # Load the six AX tools up front instead of behind ToolSearch.
        "ENABLE_TOOL_SEARCH": "false",
        # No general-purpose subagent that could inherit tools.
        "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS": "1",
        # No update checks, error reporting or other calls besides the model's.
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        "DISABLE_TELEMETRY": "1",
    }
