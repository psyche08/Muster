# Connect a private model provider

## Built-in provider module

On the host Mac open Settings → Provider & Route. Choose Custom API for
a compatible HTTP endpoint or select an installed provider. The Providers
tab searches names, addresses and advertised models. Disabled entries
remain editable. For a direct service assignment, switch the service in
Agent before disabling its only provider. Save changes after editing.

For SSO choose Sign in and confirm the browser launch. The extension
owns the authorization flow and stores its credentials. Select the
registered account after sign-in. Use Reconnect provider on an old
binding after changing accounts. No request can select a new account by
name. In Routing add the provider to a group and explicitly allow external
access. Test the saved route. A model listing only reports declared IDs.
In Agent choose the group for each service. Chat providers can serve
translation. AX needs tool support and Chat or Messages.

### Third-party adapter contract

Install only code you trust to run as your local account and see the
prompts sent to it. The Unix host reads up to 64 directories in
`~/.config/muster/providers`. The root and each registration directory
must belong to the desktop owner with mode 0700. Choose an ID of 1–128
ASCII letters, digits, underscores or hyphens. Place a regular owner-only
`provider.json` in the directory. Use at most 32 KiB and 128 model IDs.

```json
{
  "name": "Example service",
  "protocol": "chat",
  "models": ["example-text"],
  "tools": false,
  "sso": true,
  "request": "request-session-one"
}
```

- Use one of `chat`, `messages` or `responses`. The model list and tools
  capability must match the service. The adapter accepts text and optional
  client tools. Images and token counting are unavailable.
- For SSO install an owner-only executable named `login`. Before the first
  login omit `request`. Login receives no arguments or prompt. It has 330
  seconds to finish, atomically replace the manifest with one containing
  a new account-specific request name, and exit zero. Change this name
  whenever the account changes. The directory ID and exact manifest bytes
  identify the binding. Keep them stable during ordinary token renewal.
- Install the request executable in the same directory. Its name follows
  the ID rules. A link to an owner-controlled executable is allowed.
  Executables must belong to the user and must not be writable by others.
  Bind each request entry to one account and reject a stale login.
  A provider with its own authentication can omit `sso` and `login`.
- musterd executes the request program directly with no arguments,
  a minimal environment and a single JSON document on stdin. Return the
  selected protocol's JSON or SSE on stdout. Exit zero on success. An
  unsuccessful exit ends the attempt without retrying another account.
  The daemon ignores stderr. Do not put credentials on either stream.
  The [gateway limits](MODEL_GATEWAY.md) apply to responses.
- To remove an extension, change affected service selections and routes,
  remove the provider, then uninstall the local directory. Revoke its
  upstream login separately. Never put credentials in the manifest.

## Standalone bridge compatibility

Use a [regular provider](MODEL_GATEWAY.md#configure-and-roll-back) when
the service accepts a long-lived bearer or API key at a compatible API root.
For an existing CLI login, a short-lived SSO token or a private wire format,
run `muster-provider` locally under the desktop owner's account. Each process
serves one model and one protocol. The desktop app does not install or launch it.

| What the service accepts | What to run |
| --- | --- |
| A short-lived bearer at a fixed HTTPS inference URL | Pass `--endpoint` and a token helper. The helper receives no prompt. |
| Private headers, application identity, audience exchange, uploads or custom framing | Omit `--endpoint`. A request helper owns the entire upstream exchange and translates the response. |
| An interactive terminal with no supported programmatic interface | Obtain a supported API or CLI adapter first. A text transcript cannot preserve tool calls or approvals. |

## Try a local fixture

Build with `cargo build --locked -p muster-provider` from `src/muster`.
Use the resulting executable on your PATH or substitute its full path below.
On a Unix host with Python 3 and OpenSSL, run this in a fresh shell.

```sh
umask 077
work=$(mktemp -d)
openssl rand -hex 32 > "$work/bridge.key"
cat > "$work/fixture" <<'PY'
#!/usr/bin/env python3
import json, sys
request = json.load(sys.stdin)
if request.get("stream") or request.get("tools"):
    sys.exit(1)
reply = {"role": "assistant", "content": "MUSTER_OK"}
print(json.dumps({"choices": [{"message": reply, "finish_reason": "stop"}]}))
PY
chmod 700 "$work/fixture"
printf 'Private test directory: %s\n' "$work"
muster-provider --model example-text --protocol chat \
  --helper "$work/fixture" < "$work/bridge.key"
```

1. Use the printed root including `/muster-provider` in the desktop
   provider editor. Use Bearer and enter the contents of `bridge.key`
   through the private credential field. Never use the upstream token here.
2. Save and fetch models. This lists only `example-text`, without executing
   the helper. Create a single-member group with that ID and Chat.
   Leave tools, images, remote use and tasks disabled.
3. Enable external access for this test group. The host treats the reserved
   bridge address as external even on loopback. Without consent the group
   must fail to save. Direct service bindings to the bridge are rejected.
4. Test the saved route and expect `MUSTER_OK`. This fixture sends nothing
   to a real service. A successful probe verifies only the non-streaming path.
5. Remove the test group and provider, stop the process and discard the
   private test directory. Use a fresh bridge key for a real integration.

## Connect an existing login

Sign in through the provider's approved tool before starting the bridge.
For browser-based OAuth or OpenID Connect, the tool owns the registered
client, system browser, state, PKCE, callback, token validation, renewal
and sign-out. Use an access token intended for the inference API. If the
service needs a different audience or a separate application identity,
let the helper handle that exchange. Do not forward an ID token, a refresh
token or browser cookies. No browser extension is required by the bridge.

These are command templates. Replace the executable, model and destination
with the values approved for your installation. Create a separate private
key file for each instance as above. Use `--port` for a stable local port.

```sh
muster-provider --model example-text --protocol responses --port 49081 \
  --endpoint https://inference.example.org/api/responses \
  --helper /opt/example/bin/model-access-token < "$HOME/.example/response.key"

muster-provider --model example-tools --protocol messages --port 49082 \
  --helper /opt/example/bin/model-request < "$HOME/.example/message.key"
```

**Token helper.** The bridge runs the executable once per request, without
arguments or stdin. Return a single bearer token on stdout, at most 8192
bytes including the optional line ending, and exit zero within 30 seconds.
A wrapper can invoke the approved CLI with fixed arguments. Bind that
wrapper to one account and audience. Failure returns HTTP 401. The bridge
posts to the exact HTTPS URL, without redirects, proxy discovery or
automatic retries. Upstream error bodies and headers are discarded.

**Request helper.** Read a single JSON object from stdin through EOF.
Write a native JSON object to stdout, or native SSE when `stream` is true.
Exit zero on success. The bridge invokes the absolute executable directly,
without arguments. Use a native executable on Windows. Do not start an
interactive agent or execute requested tools. Preserve tool IDs, arguments,
results, stop reasons and stream termination. Reject unsupported inputs
before sending them. Keep diagnostics and credentials off stdout, including
inside stream events. A failed process cannot retract already emitted data.

Both helpers run as the owner with an allowlist of home, path, locale and
temporary directory variables. They are trusted programs with normal
account privileges. Install them in an owner-controlled directory.
Authenticate before serving requests. On account or destination changes,
stop the bridge, rotate its local key and create a new route and session.
Do not reuse a running route for a new account. Revoking the upstream
login and removing the provider from Muster are separate operations.

## Wire contract and limits

The listener binds only `127.0.0.1` and requires a dedicated random 32-byte
key in hexadecimal. It checks Host and rejects Origin, query strings and
unknown paths. Paths below are relative to the printed root.

| Protocol option | Allowed inference POST |
| --- | --- |
| `chat` | `/v1/chat/completions` |
| `messages` | `/v1/messages` |
| `responses` | `/v1/responses` |

Only `GET /v1/models` and the selected POST are available. No token
counting, WebSocket, arbitrary URL or arbitrary command endpoint is
provided. The bridge accepts eight connections, 32 MiB in each direction
and five minutes per connection. The host can enforce tighter limits.
Test streaming and tool round trips with synthetic inputs before enabling
native CLI sessions. Grant remote control and task use separately.
