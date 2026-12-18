"""Point the Agent SDK at musterd's loopback gateway and nothing else.

The addon never reads an API key (archived ADR 0534 D3). `muster ax session` returns
a loopback endpoint and a short-lived token; musterd swaps the token for the
owner's real credential. The Agent SDK runs the Claude Code binary, which
resolves its endpoint and credentials from its environment (this process's
environment merged with options.env), and an inherited key, OAuth token,
custom header or cloud-provider switch could win over the session. So every
such variable is removed from this process before the SDK starts, and the
session is set explicitly in options.env.

The gateway is on loopback, so it is added to NO_PROXY: an inherited
HTTP(S)_PROXY must not carry the session token to a proxy.
"""

from __future__ import annotations

import os
from typing import Mapping, MutableMapping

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
LOOPBACK_HOSTS = ("127.0.0.1", "localhost", "::1")
# Claude Code's limit on one MCP tool result, in tokens (its default is 25,000).
# A snapshot page is at most about 40,000 characters (prompts.PAGE_CHARS); app
# text in CJK scripts can come close to one token per character.
MCP_OUTPUT_TOKENS = 50_000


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


def no_proxy(environ: Mapping[str, str] | None = None) -> str:
    """The inherited NO_PROXY and no_proxy entries, then the loopback hosts, without duplicates."""
    env = os.environ if environ is None else environ
    entries: list[str] = []
    seen: set[str] = set()
    for value in (env.get("NO_PROXY", ""), env.get("no_proxy", ""), ",".join(LOOPBACK_HOSTS)):
        for entry in value.split(","):
            entry = entry.strip()
            if entry and entry.lower() not in seen:
                seen.add(entry.lower())
                entries.append(entry)
    return ",".join(entries)


def session_env(session: AxSession, environ: Mapping[str, str] | None = None) -> dict[str, str]:
    """options.env for the Agent SDK: the loopback gateway, its token, and no extras.

    environ is the (already scrubbed) environment the SDK merges this into,
    os.environ by default.
    """
    env = os.environ if environ is None else environ
    bypass = no_proxy(env)
    out = {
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
        # Requests to the loopback gateway never go through a proxy.
        "NO_PROXY": bypass,
        "no_proxy": bypass,
    }
    out["MAX_MCP_OUTPUT_TOKENS"] = mcp_output_tokens(env)
    return out


def mcp_output_tokens(environ: Mapping[str, str] | None = None) -> str:
    """MAX_MCP_OUTPUT_TOKENS for the run: at least MCP_OUTPUT_TOKENS, room for one snapshot page.

    The inherited value wins only when it is a higher positive integer: a lower
    one would cut snapshot pages, which are a fixed size.
    """
    env = os.environ if environ is None else environ
    try:
        inherited = int(env.get("MAX_MCP_OUTPUT_TOKENS", "").strip())
    except ValueError:
        inherited = 0
    return str(max(inherited, MCP_OUTPUT_TOKENS))
