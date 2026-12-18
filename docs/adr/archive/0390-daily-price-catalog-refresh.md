# ADR 0390: Refresh the turn price catalog daily on desktops

- Date: 2026-12-07
- Status: Superseded by [ADR 0013](../0013-agent-providers.md) on 2026-12-18 (was: Accepted; source, tests and a live download verified, installed desktops pending)
- Domain: providers
- Related: [ADR 0210](0210-refresh-turn-pricing.md), [ADR 0375](0375-turn-usage-for-new-conversations.md), [ADR 0153](0153-large-session-history-costs.md), [ADR 0228](0228-hourly-redacted-log-upload.md), [Agent interface](../../AGENT_INTERFACE.md)

## Context

Turn costs are estimates from a price catalog compiled into `muster-agent`
(ADR 0210). New models and changed rates reached users only with a release,
so between releases new models showed "unavailable" and changed rates
showed old amounts. The bundled catalog was also three weeks old.

## Decision

- **Bundled catalog refreshed.** `scripts/refresh-usage-prices.py` imported
  ccusage revision `2228f9519a6f7d84eb9caf95c75a656cdc2d0b64` (2026-12-07).
  The catalog grows from 170 to 220 model IDs; 17 existing entries changed
  rates.
- **Swappable catalog.** `muster_agent::price_catalog` holds the catalog in
  use behind a lock. It starts as the bundled snapshot. `install(prices, tiers)`
  takes the two published tables, `usage-prices.json` and
  `usage-price-tiers.json`, and validates them:
  - every base entry prices input and output;
  - every rate is finite, non-negative and at most 10,000 USD per million
    tokens;
  - every context tier has a size;
  - speed multipliers are in (0, 100];
  - the date is an ISO day and a revision is named;
  - the table holds at least half as many models as the bundle.

  A valid download replaces the catalog only when its date is not older than
  the bundle's and its revision differs from the one in use. Models the
  download lacks keep their bundled rates. Estimates and `pricing_date` read
  the current catalog.
- **Daily check in musterd.** `musterd/src/price_refresh.rs` runs on desktop
  and server daemons, never on phones.
  - **Source:** the two tables as published on this repository's main branch
    (`raw.githubusercontent.com/psyche08/Muster/main/...`), about 40 KB in
    all. Refreshing the repository's tables with the script therefore reaches
    every installed desktop within a day, without a release.
  - **Cache:** the last download is kept in `usage-prices.json` beside the
    store, and a restart installs it at once.
  - **Schedule:** the first check waits 1 to 10 minutes after start. Later
    checks are 24 hours apart, retried after an hour on failure, and waits
    are capped at an hour so a Mac that slept checks soon after waking.
  - **Transport:** responses over 4 MiB are refused. The client uses the
    platform's certificate verifier, like the other cloud requests.
- **Cache key.** History projections (ADR 0153) store priced turns, so their
  cache key now includes the catalog revision. A new catalog prices reopened
  history again. Old projection files fall to the existing size-bounded
  prune.
- **Opting out.** Only the daemon binary turns the check on.
  `--no-price-refresh` or `MUSTER_PRICE_REFRESH=off` keeps the bundled
  catalog. Tests and embedded daemons never fetch.

## Alternatives

- **Fetch models.dev's full catalog.** It is the upstream of ccusage's
  snapshot, but it is about 6.7 MB and covers every provider. It timed out
  repeatedly on this machine's network. Its entries would also skip the
  repository's review and its supplements (Mythos 5.2, Claude fast-mode
  multipliers).
- **Fetch ccusage's snapshot.** It is about 670 KB, and it would need the
  import script's filtering and supplements reimplemented in Rust.
- **Fetch while reading sessions.** ADR 0210 rejected this, because history
  would then depend on the network. Here the network only replaces a cached
  table in the background, and offline history keeps using the last valid
  catalog.

## Consequences

- Installed desktops pick up new models and rates within a day of the
  repository's tables changing. Somebody still has to run the import script
  and land the change: nothing refreshes the repository's tables
  automatically, and the repository's GitHub Actions are switched off.
- A turn's estimate can change after a refresh, because estimates are not
  frozen per turn. The footer's date says which catalog priced it.
- Each desktop makes one roughly 40 KB request a day to GitHub.

## Verification

- **Source and tests:**
  - `price_catalog` tests cover installing a newer download (new model added,
    bundled models kept), refusing an older or identical revision, refusing
    implausible rates, missing input or output, tiers without a size, a
    shrunken table, a bad date and malformed tiers, and that the bundled
    tables pass the same checks.
  - `price_refresh` tests cover the daily schedule and a missing, corrupt or
    refused cache.
- **Live download:** the ignored test
  `the_published_tables_download_and_validate` downloaded the tables then on
  main (2026-11-14 catalog) and validated them on 2026-12-07.
- **Pending:** a desktop running a release build that installs a newer
  published catalog.
