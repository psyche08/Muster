# ADR 0542: Review agent through a model gateway, in homes of its own, signed with a stable identity

- Date: 2026-12-18
- Status: Accepted; source, tests, Developer ID build and installation verified; a Claude round through the gateway verified; a Codex round through the gateway pending
- Related: [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (Codex's own home), [0539](0539-review-agent-native-macos-app.md) (the macOS app, signed ad hoc)

## Context

The owner set three requirements for the review agent on the M4mini:

- **One gateway for both reviewers.** Claude and Codex must both use the
  CatBoss gateway on that Mac (`127.0.0.1:3425`). The models are
  `anthropic/claude-opus-5-5` and `openai/gpt-6.3-astra`. The owner's own
  Claude plan and a ChatGPT sign-in must not be used.
  - Until now, Claude could use only an Anthropic API key or the signed-in
    plan.
  - Codex could use only its own sign-in (ADR 0537).
- **Separate session folders.** Claude and Codex keep their sessions under
  a folder that the config chooses. The default is `~/.code-review-agent`.
  On the M4mini it is `/Volumes/Developer/CodeReviewer`.
  - Until now, only Codex had a home of its own (`<state_dir>/codex`).
  - Claude Code ran with the operator's `~/.claude`. That folder holds the
    plan's sign-in and the transcripts of the operator's own sessions.
- **A stable signature.** Builds that are tested and used on the M4mini must
  be signed, so that macOS privacy (TCC) permissions are kept. The bundle ID
  is `dev.linsheng.muster.review-agent`.
  - Until now, the app (ADR 0539) was signed ad hoc as
    `dev.muster.review-agent`.
  - An ad hoc signature changes with every build, so macOS asks for every
    permission again.
  - Round 1 of PR 510 failed while macOS was asking whether the app could
    use a removable volume.

## Decision

- **`auth.mode = "gateway"`.**
  - Settings in `[auth]`:
    - `gateway_url` is the gateway's base URL, without `/v1`.
    - `gateway_key_env` (default `REVIEW_AGENT_GATEWAY_KEY`) or
      `gateway_key_command` holds the key, for a gateway that wants one.
  - Claude Code gets these variables:
    - `ANTHROPIC_BASE_URL`, set to the gateway;
    - `ANTHROPIC_AUTH_TOKEN`, set to the key, or to a placeholder when the
      gateway takes no key;
    - `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, so that telemetry, error
      reports and update checks do not go to Anthropic.
  - `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN`
    are removed from the engine's environment, so that no Anthropic
    credential reaches the gateway.
  - Codex gets a model provider of its own, `review_gateway`.
    - It points at the gateway's Responses API, `<gateway_url>/v1`.
    - It sets `env_key` only when there is a key.
    - The key goes only into the Codex process's environment. Shell commands
      still get only the core variables.
  - `[model] name` and `[codex] model` name the gateway's model IDs.
  - `claude-login` and `codex-login` report that the gateway needs no
    sign-in.
  - The key's variable is a credential like the others:
    `sandbox.env_passthrough` refuses it, and notifications remove it.
- **Homes of its own.**
  - `state_dir` now defaults to `~/.code-review-agent` (before:
    `~/.review-agent`).
  - `model.home` defaults to `<state_dir>/claude`, mode 0700. Claude Code
    gets it as `CLAUDE_CONFIG_DIR`.
  - `codex.home` stays `<state_dir>/codex`.
  - `review-agent claude-login [status]` runs the SDK's bundled Claude Code
    (`auth login` or `auth status`) in Claude's home, without any key or
    token in its environment. This is for subscription mode without a
    token.
  - The app's Settings get a Claude tab next to the Codex tab.
- **The app's identity.**
  - The bundle ID is `dev.linsheng.muster.review-agent`.
  - On the owner's Macs the app is built with
    `packaging/build_app.py --sign <SHA-1>`, using the Developer ID of team
    89LGY6BD53. A signature with that identity satisfies the designated
    requirement that macOS stored when the permission was granted, so the
    permission is kept across rebuilds.
  - A build for local use is not notarized.
  - The README explains why, and that `--sign` takes a hash when the
    keychain holds several certificates with the same name.
- **On the M4mini.**
  - The config stays at `~/.config/review-agent/review-agent.toml`.
  - It sets `state_dir = "/Volumes/Developer/CodeReviewer"`.
  - The signed app is installed in that folder.
  - Build products go to `/Volumes/Developer/Build/CodeReviewer`.
  - The owner chose to start this store empty. The old `~/.review-agent`
    is left untouched.

- **Several models through Codex.** On 2026-12-21 the owner asked for four
  reviewers: Claude, plus three models through CatBoss
  (`catpaw-cli/gemini-4-neon`, `catpaw-cli/glm-5.4`, `catpaw-cli/kimi-k3`).
  Claude's main session merges their reviews.
  - `[codex] models` lists the models. Each one is a Codex reviewer of its
    own, with its own thread per PR. It is named after the model, for
    example `gemini`, `glm` and `kimi`.
  - Several threads are stored as JSON in the review's `codex_thread_id`.
    A lone `codex` reviewer still stores a plain thread id.
  - In the challenge step, each reviewer checks every other reviewer's
    findings. A finding is dropped when more reviewers refute it than
    confirm it. With two reviewers this is the old rule.
  - Provenance names every reviewer who found the finding, then who
    confirmed, disputed or refuted it.
  - A reviewer that fails drops out of the round, and the others go on.
    Only Claude's failure fails the round.
- **What each task used.** Added 2026-12-21.
  - A gateway may charge some models from a quota of its own, in its own
    unit, rather than in USD. The operator describes that in `[meters]`
    rules, one per model glob: token prices, an optional unit with its
    rate per USD, what to show (cost, units or both), and whether the
    amount counts against `budget.monthly_usd`.
  - Each agent turn reports its tokens per model. The first matching rule
    prices them; with no prices in the rule, Claude keeps its own reported
    cost and Codex the `[codex]` prices.
  - For Codex, a turn counts only the tokens it added to the thread, so a
    resumed reviewer thread is not charged again for earlier turns.
  - Uses are stored with each ledger row and per event. The round report,
    the app's round view and chat results show them.
  - `budget.per_round_usd = 0` removes the cap per round; the month's
    budget still bounds every round. A round that reaches a step's cap
    names the step, its cap and how the round's budget was split.
  - The engine does not read the gateway's own figures. The operator sets
    the rate, for example from the gateway's quota page; the shown units
    are an estimate.

## Alternatives

- **Read each task's use from the gateway's own usage API.** It would give
  the gateway's own prices, but the API is the gateway's own, unversioned
  and not part of the OpenAI or Anthropic protocols, and its sessions do
  not all map to one task. Operator-set rules work with any gateway. Not
  chosen.
- **Connect the reviewers with `catboss claude` and `catboss codex`.** These
  commands rewrite the agents' own settings files, so they would change the
  owner's own agents. Reviews also do not load settings
  (`setting_sources=[]`). Not chosen.
- **API key mode with `ANTHROPIC_BASE_URL` in the environment.**
  - It would need a key that looks like an Anthropic key.
  - It would leave an inherited base URL in place silently.
  - Codex has no matching mode.
  - An explicit mode can also clear the other credentials. Not chosen.
- **Keep Claude on `~/.claude`.** The plan's sign-in and the operator's own
  sessions would stay mixed with reviews of untrusted code, and the owner
  asked to separate them. Not chosen.
- **Keep the ad hoc signature, or use a self-signed certificate.**
  - macOS ties the permissions of an ad hoc app to one build.
  - A self-signed certificate needs a trust setup on every Mac.
  - The Developer ID already exists. Not chosen.
- **Move `~/.review-agent` into the new default automatically.** The owner
  chose an empty store. A move would also take sessions whose Claude
  transcripts are in `~/.claude`, where the new home cannot resume them.
  Not chosen.

## Consequences

- A config without `state_dir` now uses `~/.code-review-agent`. Data in
  `~/.review-agent` is not read. Set `state_dir` to keep using it.
- Subscription mode no longer uses the plan's sign-in in `~/.claude`. Sign
  in once with `claude-login`, from Settings, or with a
  `CLAUDE_CODE_OAUTH_TOKEN`.
- The gateway receives the review prompts and the code under review. Use
  only a gateway you trust.
- Through a gateway, the ledger records the SDKs' cost estimates at list
  prices, not what the gateway charges. Codex's cost is 0 unless `[codex]`
  or a `[meters]` rule sets prices. A rule's units are only as accurate as
  its rate.
- A model behind the gateway may not hold to the output schema that the
  Codex SDK passes on. On 2026-12-21, `catpaw-cli/gemini-4-neon` returned
  findings with no `project` and with `description` for `detail`. The panel
  then raised `KeyError: 'project'`, and four MCode rounds failed with
  Claude's review lost. The Codex runner now handles such answers in three
  steps.
  - It patches slips whose intent is plain: a field under another name
    (`description` for `detail`), extra fields, a missing string, list or
    nullable field, a missing `project` (the PR's own), and text where an
    object is expected.
  - If the answer still breaks the schema (for example `severity: "docs"`),
    it asks once more in the same thread, naming what is wrong.
  - A second miss fails Codex only, and the round goes on with Claude's
    review.
  Of that day's six Gemini answers, four pass after patching.
  - The first four-reviewer rounds the same day showed more slips:
    - glm and kimi gave `checks` as text, a design verdict of their own
      (`appropriate`, or prose), no top-level `verdict`, and `null` for
      `file`.
    - An enum field that is missing, or holds a value of the model's own,
      now gets a value that claims nothing, where the field has one. The
      verdict becomes `comment`, since Claude's synthesis makes the round's
      verdict. The design verdict becomes `n/a`, with the prose moved into
      the rationale. A check becomes `skipped`.
    - A severity or category has no such value, so a wrong one is still
      asked for again.
    - Of the day's 15 answers from the three models, 13 pass after
      patching. The two that fail are Gemini's, with a category given as
      the severity.
- A Developer ID build needs that identity in the keychain. Notarization is
  still needed before the app is given to other people.

## Verification

- **Source and tests.**
  - `pytest` on macOS (Python 3.13): 84 passed, 1 failed.
    - The failure is `test_shell_mode_reports_ready_and_ends_with_its_app`.
      It reads `/proc`, which exists only on Linux, and it fails on macOS
      without this change too.
  - New tests cover:
    - gateway credentials and the clearing of other credentials;
    - the default homes and the gateway's config checks;
    - Codex's gateway provider and its key;
    - `claude-login` and `codex-login` in gateway mode;
    - `claude-login` in Claude's home without credentials;
    - `CLAUDE_CONFIG_DIR` in the runner's options.
  - Later, tests for the schema check: an answer off the schema is asked
    for again, a second miss fails that engine, and the checker reports
    missing, extra and mistyped fields; small slips are patched without
    another turn. `pytest`: 98 passed, the same 1 failed.
  - Tests for several reviewers:
    - four reviewers challenge each other;
    - the majority rule drops a finding;
    - provenance and stored threads are correct;
    - a failed reviewer leaves the round to the others;
    - reviewers are named after their models.
    `pytest`: 101 passed, the same 1 failed.
  - MCode cannot attach a comment to a line outside the PR's diff. On PR
    1473, two of three findings were skipped for that reason and never
    posted. Such findings now go into the general comment, each with its
    place. With the neutral enum values, `pytest` gives 103 passed and the
    same 1 failed.
  - `swift test`: 23 tests, 1 skipped (live engine).
  - `macos/scripts/check-strings.py`: 172 keys, 0 problems.
- **Gateway.** On the M4mini, CatBoss answered `/v1/models` with and without
  a placeholder key, and it served `/v1/messages` and `/v1/responses`.
- **Build and signing.** `build_app.py --sign` with the Developer ID
  produced an app whose identifier is `dev.linsheng.muster.review-agent`,
  with a secure timestamp and the hardened runtime.
  `codesign --verify --deep --strict` passed. The app is not notarized.
- **Installation.** The app was installed in
  `/Volumes/Developer/CodeReviewer` with an empty store.
  - At first launch the engine did not start within the app's 90 seconds,
    probably while a macOS permission prompt waited.
  - It started after Restart Engine.
  - `claude-login status` and `codex-login status` print the gateway message.
- **A round through the gateway.** Round 1 on PR 510 reviewed its own head
  (`4347bd20`).
  - Claude made 28 requests through CatBoss, and all succeeded.
  - The verdict was Comment, with no findings, and the comment was posted
    on the PR. It held no local paths, account names or keys.
  - The SDK's estimate for the round was $0.88.
  - Codex's first request got HTTP 402, because the OpenAI account behind
    the gateway had no credit left. The round recorded the failure and went
    on with Claude only.
  - Earlier the same day, a direct Codex call through the same provider
    answered, with reasoning effort `high`. A round with Codex is pending.
- **Desktop markers.**
  - Claude Code started from a shell inside the Claude desktop app inherits
    that app's environment. Its requests then say `claude-desktop` and
    `Anthropic-Client-Platform: desktop_app`.
  - The account behind the gateway refused such a request for want of
    purchased credit, while plain requests and Claude Code started with a
    clean environment were paid from the plan's monthly API credit.
  - The app's engine starts with a clean environment, so its requests
    carry no such markers.

## Addendum 2026-12-22: the budget calibrated against the gateway's balance

The engine's SDK estimates drifted from the real credit. They showed $90.16
spent of a $100 budget, while the plan's monthly credit is $200 and CatBoss
read the Anthropic balance as about $127.19, that is $72.81 spent.
Anthropic's API has no endpoint for the credit balance. The Usage and Cost
Analytics API reports spend only, and needs an Admin API key, which an
individual Console account cannot create. CatBoss already reads the
balance and lists it in `/v1/catboss/quotas`.

- `budget.source = "gateway"` (only with `auth.mode = "gateway"`)
  calibrates the ledger. It counts spent as `monthly_usd` − balance, plus
  the ledger's own records after the balance's `readAt`.
- Without a reading, the ledger uses its own estimates. This covers a
  gateway that is down, a missing balance entry, or a reading from before
  the cycle.
- Readings are cached for 60 s.
- `review-agent budget` says which balance it used.
- On the M4mini the budget is now `monthly_usd = 200` with
  `source = "gateway"`. A dry run on the live database gave $72.81 used and
  $127.19 left, which matches CatBoss.
