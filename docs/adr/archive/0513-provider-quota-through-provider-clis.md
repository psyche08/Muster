# ADR 0513: Provider quota through the provider CLIs

- Date: 2026-12-16
- Status: Superseded by [ADR 0013](../0013-agent-providers.md) on 2026-12-18 (was: Accepted; source verified, installed menu check pending)
- Domain: providers
- Related: [0500](0500-apple-session-inspection.md)

## Context

The menu shows subscription windows only for Codex and, after manual setup,
for Claude. The Claude source is the optional status line filter of ADR
0500, so most people see no Claude weekly limit. Orca (MIT, published
source) shows Claude's weekly limit, Gemini's and Grok's. Its sources were
read to decide which ones Muster can use:

| Provider | Orca's source | Credential | Documented |
| --- | --- | --- | --- |
| Claude | `GET api.anthropic.com/api/oauth/usage` | Claude Code's OAuth token, read from the keychain or `.credentials.json` | No |
| Claude | Status line `rate_limits` | None | Yes |
| Claude | `rate_limit_event` in stream JSON | None | Yes, units unstated |
| Gemini CLI | `cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota` | Gemini CLI's OAuth file, refreshed with the client secret taken from the CLI bundle | No |
| Antigravity | `agy usage --output-format json` | None; `agy` signs in itself | Yes, in `agy --help` |
| Grok | `grok usage --json` | None; `grok` signs in itself | In the CLI's help |
| Grok | `cli-chat-proxy.grok.com/v1/billing` | Grok CLI's token file | No |

Claude Code also answers a `get_usage` control request on its stdio
channel. The Agent SDK types document it, marked experimental: the plan
windows that `/usage` shows, as a 0–100 utilization with an RFC 3339 reset
time. Claude Code fetches them under its own sign-in, without a model turn.

## Decision

- Read Claude, Antigravity and Grok windows by running each provider's own
  CLI. Muster never reads, holds or sends a provider token, and calls no
  provider endpoint itself. Parsing and probing live in Shared Rust
  (`muster-agent::provider_quota`). The menu reader in `muster-app-core`
  schedules the probes and merges their answers. The Apple shell renders
  the same `SubscriptionWindow` rows as before.
- Claude: start `claude` in print mode with stream JSON,
  `--safe-mode` and `--no-session-persistence`, send one `get_usage`
  control request and stop the process after the answer. The windows are
  the five-hour and weekly limits, Opus and Sonnet weekly limits, and the
  model-scoped weekly limits such as Fable's, labelled `Claude <model>`.
  Safe mode keeps hooks, MCP servers and plugins from starting.
- Antigravity: run `agy usage --output-format json` only when
  `agy --help` lists `usage`, with the CLI's auto-update disabled. The
  group with `gemini-` buckets is labelled `Gemini`; other groups are
  labelled `Antigravity <group>`. Disabled buckets are unmetered and are
  skipped. A bucket with no reset time is also skipped.
- Grok: run `grok usage --json` only when `grok --help` lists `usage`,
  so an older CLI never receives the word as a prompt. Its one window is
  weekly, or monthly when the period says so.
- A probe runs only when the menu panel opens and its last answer is due:
  every 10 minutes for Claude, because its usage endpoint refuses frequent
  reads, and every 5 minutes for the others. A missing CLI or one with no
  usage command is retried after an hour. A failed probe is retried after
  10 minutes, and its last answer stands meanwhile. Each probe has a
  30-second limit and a 1 MiB output limit. The panel first shows what is
  already known, and again after due probes finish.
- When the status line file and a probe both report a Claude window, the
  later observation is shown. Expired windows are still dropped, and each
  window must reset within its own span.

## Alternatives

- Calling the Claude, Gemini CLI or Grok billing endpoints directly would
  need Muster to read another application's OAuth tokens and depend on
  undocumented private endpoints. The Gemini CLI route would also need its
  OAuth client secret. Not chosen: the documented CLI routes cover Claude,
  Gemini (through Antigravity) and Grok without that risk.
- Reading `rate_limit_event` from Muster's own Claude sessions gives one
  window per event, only while Muster runs a turn, and the SDK leaves the
  units unstated. It may be added later as a passive source.
- Running probes in the daemon would expose the windows to other devices.
  ADR 0500 keeps the menu local, so the probes stay with the menu reader.

## Consequences

- A Claude Code, Antigravity or Grok sign-in on this Mac now shows its
  windows without setup. The status line filter is still optional.
- Each due probe starts a CLI process for a few seconds. Claude Code's
  `get_usage` is experimental, so a changed response shape shows no Claude
  probe windows until the parser is updated. The status line remains a
  fallback.
- Gemini CLI quota (Code Assist), Copilot, Cursor and the other providers
  Orca reads through private endpoints are not shown.
- The provider labels are product names and stay untranslated. No new
  interface text was added.

## Verification

- Source and tests: `muster-agent` tests cover the `get_usage` response,
  the control-response match, Antigravity groups, Grok output and the help
  check. `muster-app-core` tests cover probe scheduling, retries and the
  merge order.
- Local CLI evidence on one Mac, before any code ran: Claude Code
  2.1.347 answered `get_usage` in about 5 seconds with a weekly and a Fable
  weekly window. `agy` 1.5.31 answered `usage` with Gemini and third-party
  groups. Grok's CLI was not installed, so the Grok path is verified only
  against the output shape Orca parses.
- The ignored `installed` test then ran the Rust probes against those CLIs.
  Claude returned its weekly and Fable weekly windows, and Antigravity
  returned the Gemini weekly and five-hour windows. Grok reported
  unavailable. No Claude session file was written.
- `cargo fmt --check` and `cargo clippy --all-targets` reported nothing new
  for `muster-agent` and `muster-app-core`. The public content check found
  nothing. The i18n check still reports the 18 problems already on `main`.
- Not done: an installed Muster build showing the rows in the menu, and
  any Windows, Linux or mobile check. The menu exists only on macOS.
