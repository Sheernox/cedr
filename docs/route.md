# Cedr Route: design contract

The frozen contract for `cedr route` and the MCP server. A change to any shape below lands here first, then in the code.

## Scope

Route config, readings sources (including built-in readers), machine checks, pool states, preview versions, the pick, cascades, route tags, `--format t3`, local history, verdicts, stats, sync with the cedr.dev app (history, shared routes and the machine snapshot), and the MCP tools. Council has its own contract: [council.md](council.md).

Out of scope: `run` mode (starting vendor CLIs), hook templates, and the GitHub App.

## Layout

| Path | What |
|---|---|
| `crates/cedr-route/` | Library: config, readings, pool, pick, tag, history |
| `crates/cedr/` | The `cedr` binary: `cedr route ...` and `cedr mcp` over `cedr-route` |
| `fixtures/route/` | Configs and readings for tests |

## Config: `routes.toml`

Found in this order: `--config PATH`, `$CEDR_ROUTES`, the nearest `.cedr/routes.toml` from the working directory upwards, then `$XDG_CONFIG_HOME/cedr/routes.toml` (default `~/.config/cedr/routes.toml`). Routing is per person (it balances their plans), so the user file is the usual home; a repo file overrides routing for that repo. Automatically discovered repo files cannot supply `[[readings]]`, `[sync]` or `[machine]`: those sections are ignored with a warning and taken from the user file instead. File readings resolve relative to that user file. Built-in readers for harnesses absent from the repo routes are skipped. Repo harness commands must be program names, not absolute paths. `--config` and `$CEDR_ROUTES` explicitly select trusted files and retain machine settings and executable readings.

Built-in Codex, Muse and Grok account probes run from the home directory (or the temporary directory when no home is set), so the current checkout cannot configure those probes. `cedr doctor` reports ignored repository machine settings as a warning.

**Upgrade step:** move machine sections from repository files into `~/.config/cedr/routes.toml`, or explicitly select a file you trust. Repository files must not choose where a stored API key is sent.

```toml
version = 1

[evaluation]              # optional: when the routes were last re-checked
last = "2026-10-25"       # optional; without it nothing is stale, and models alone drives the preview gate
stale_days = 35           # default 35; older evaluations print a warning
models = ["codex/gpt-6.1-sol"]
preview = "trial"         # trial (default) | hold | use: what a pick does with a version models does not list (see Preview versions)

[thresholds]              # optional; defaults shown (see Thresholds)
fresh_seconds = 600       # oldest reading treated as live
session_conserve = 85
weekly_conserve = 85
out = 90                  # sets session_out and weekly_out, which can also be set apart
conserve_sizes = ["small"]            # work sizes a plan in conserve still takes
unknown_sizes = ["small", "medium"]   # work sizes a plan with an unknown state still takes

[orchestrator]            # optional: the agent that delegates; its pool is shown in every tag (see Route tag)
harness = "claude"
model = "opus"

[harnesses.claude]        # one per plan the user pays for; the id is used in targets
expect = ["five_hour", "seven_day"]   # window ids that must be in its reading
effort_option = "effort"  # option id that carries effort in the T3 target; omit when effort is not an option
t3 = "claudeAgent"        # T3 providerInstanceId; default: the harness id
aliases = ["claudeAgent"] # other names a readings feed may use for this harness
brief_prefix = ""         # line a brief must start with after the tag
models = []               # model ids to resolve against when no readings source lists any
billing = "plan"          # plan (limit windows) | api (a key billed per token: no windows, always ready)
command = "claude"        # optional: the program this harness runs; absent on a machine without it (see Machine checks)
reader = "claude-statusline"  # optional: the built-in reader its plan usage should come from (see Machine checks)
grant_options = {}        # optional: target options a granted pick adds, per grant (see Grants)
mode_options = { ultracode = { ultracode = true } }   # optional: target options each mode adds (see Modes)
account = "claude"        # optional: the account group it belongs to; default its own id (see Accounts)
enabled = true            # false pauses it: every pick and council skips it as `<harness>=paused`
priority = 0              # higher is used first under fill-first; any integer, default 0
weight = 1                # share under weighted, plan size under headroom, 1 to 1000; default 1
exclude_models = []       # families or ids this account never takes: skipped as `<harness>=excluded`

[harnesses.claude.thresholds]         # optional: any [thresholds] key, for this plan
weekly_conserve = 70

[accounts]                # optional: how a group's accounts are chosen between (see Accounts)
strategy = "balanced"     # balanced (default) | fill-first | round-robin | weighted | headroom | soonest-reset
weigh_by = "picks"        # what weighted counts: picks (default) | size | use
weigh_over = "24h"        # how far back weighted counts picks, 1m to 720h; default 24h
cooldown = "0"            # how long an account rests after a pick passes it in `avoid`: "15m", "2h"; "0" is off
affinity = "0"            # how long one session's picks stay on the account they started on; "0" is off

[accounts.groups.claude]  # optional, one per group: overrides `strategy`, `weigh_by` and `weigh_over` for that group
strategy = "fill-first"

[model_windows.seven_day_fable]       # a window that applies only to some models
harness = "claude"
model = "fable"           # applies to models whose id contains this; expected for them

[[readings]]              # zero or more sources, merged in order
kind = "http"             # http | file | command | t3 | codex | muse | grok | claude-statusline
url = "https://example.invalid/api/limits"   # http
# path = "readings.json"  # file (relative to the config file)
# command = ["my-limits", "--json"]          # command (argv, no shell)
# harness = "codex"       # codex, muse, grok and claude-statusline: the harness the reading is for
# config_dir = "/path/to/claude-work"        # claude-statusline: the Claude Code config directory of that harness's account
cache_seconds = 60        # http, command, codex, muse and grok; default 60

[sync]                    # optional: sync with the cedr.dev app (see Sync)
org = "acme"              # organization slug
routes = "local"          # local (default) | org: route with the org's shared routes
auto = true               # default true: sync in the background after picks, verdicts and status line captures
# url = "https://api.cedr.dev/v1"

[machine]                 # optional, this machine only
skip = ["antigravity"]    # harnesses this machine's person does not have, even when the routes name them
# name = "work-laptop"    # how the app names this machine; default the host name up to its first dot
grants = { claude = ["cyber.defense"], codex = ["cyber.defense", "cyber.offense"] }   # see Grants

[routes."security.offense"]
work = "Authorized penetration testing and proof-of-concept exploits"
requires = ["cyber.offense"]   # optional: grants the orchestrator needs to keep this work (see Grants)
candidates = [
  { target = "codex/sol", effort = "high", requires = ["cyber.offense"] },   # requires: skipped without the grant
  { target = "self" },
]

[routes."review.code"]
work = "Independent correctness and security review"
enabled = true            # default true; false always keeps the work
role = "review"           # default "general"; passed through to the orchestrator
council = false           # true: every eligible candidate, not one
candidates = [
  { target = "codex/sol", effort = "high", tier = 1 },
  { target = "claude/sonnet", effort = "high", tier = 1 },
  { target = "claude/opus", effort = "max", modes = ["ultracode"] },   # modes: from the harness's mode_options
  { target = "self" },
]

[routes."code.impl"]
work = "Bounded implementation"
judge = "review.judge"    # optional: a cascade (see Cascade); the route that judges this route's work
escalate = "code.hard"    # optional, needs judge: where work the judge escalates goes; default the orchestrator
candidates = [
  { target = "codex/luna", effort = "medium", tier = 1, sizes = ["small", "medium"] },   # sizes: only this work
  { target = "codex/sol", effort = "high" },
  { target = "self" },
]

[routes."code.impl".thresholds]       # optional: any [thresholds] key, for this route
weekly_conserve = 50

[routes."code.impl".harness_thresholds.codex]   # optional: any [thresholds] key, for this plan on this route
weekly_out = 98
```

- A target is `self` (the orchestrator keeps the work) or `<harness>/<model>`, where the harness is defined and the model is a family name (`sol`) or an exact id. `self` ends the walk, so it takes no `tier`. Validation fails on anything else, on an empty candidate list, and on an unknown `version`.
- Consecutive candidates with the same `tier` form one tier; a candidate without `tier` stands alone.
- `judge` and `escalate` name other routes in the file. Validation fails when either names an unknown route or the route itself, when `escalate` is set without `judge`, when a council has either or either names a council, when a judge route has a `judge` of its own, or when following `escalate` from a route comes back to it.
- `preview` is `trial`, `hold` or `use`; anything else fails validation.
- `sizes` limits a candidate to the listed work sizes. It must not be empty, and `self` takes none. On a council it sets which members review which sizes, and every size must keep at least the quorum (see [council.md](council.md), Config).
- The rules hash is the first 7 hex characters of SHA-256 over the file bytes.
- `command` is a program name (no `/` or `\`, no arguments) or, in a machine's own file only, an absolute path; `reader` is `codex`, `muse`, `grok` or `claude-statusline`. Both are allowed in shared routes because neither runs anything: Cedr only looks the program up and compares the hint with the local readings sources. Shared routes refuse a path, which would tell whoever edits them which files exist on members' machines. `[machine] skip` names defined harnesses or none (an unknown name is a warning, not an error, so an org dropping a harness never breaks a machine).
- A `claude-statusline` source's `config_dir` must be an absolute path. Like every readings source, it comes only from a machine's own file: shared routes refuse `[[readings]]`, and a repository's are ignored.
- `requires` (on a route or a candidate) and `[machine] grants` take grant names from the list in Grants; any other name fails validation, as do an empty `requires`, `requires` on `self`, and `requires` on a judge route. `grants` keys follow `skip`: an undefined harness is a warning. `grant_options` keys are grant names; each value is a table of option ids to string values.

- `account` names a defined harness, so several plans of one vendor (each its own harness, with its own `t3` instance) can share a group; `priority` must be an integer, `weight` 1 to 1000, and `exclude_models` names no empty entry. A name in `exclude_models` matches a candidate's model as written in the target, its resolved id, or a family the id belongs to (`opus` for `claude-opus-5-5`). A `[accounts.groups.<group>]` must be the group of some harness. `cooldown` and `affinity` are `0` or a whole number with `m` or `h` (`15m`, `2h`), and `weigh_over` is one from `1m` to `720h`. All of these are allowed in shared routes, since none runs anything or names a path.

## Thresholds

Each setting comes from the most specific layer that sets it: the route's `harness_thresholds` for that harness, then the route's `thresholds`, then the harness's, then `[thresholds]`, then the default. Within a layer `session_out` and `weekly_out` beat `out`; an `out` in a more specific layer beats either from a less specific one. Percents must be 0 to 100 and `fresh_seconds` must not be negative; anything else fails validation, except that `fresh_seconds`, `session_conserve`, `weekly_conserve` and `out` in `[thresholds]` load unchecked so older files keep working, and `cedr route thresholds` still refuses to write such a value. A conserve threshold at or above the matching out threshold means the plan goes straight from ready to out.

Route thresholds change only that route's picks. A route's `harness_thresholds` give one plan its own limits there, so a review council can use all of one plan and leave room on another; a harness it names must exist. `pools`, the orchestrator's summary and the snapshot's `pools` use the harness layer, since they answer for a plan rather than a route.

## Readings

A JSON document from each source:

```json
{
  "harnesses": [
    {"harness": "codex", "fetchedAt": "2026-10-29T01:37:14Z", "error": null,
     "windows": [{"id": "primary", "kind": "weekly", "percent": 4.0, "resetsAt": "2026-11-04T15:00:04Z"}]}
  ],
  "models": {"codex": ["gpt-6.1-sol", "gpt-6-luna"]},
  "efforts": {"codex": {"gpt-6.1-sol": {"option": "reasoningEffort", "values": ["low", "medium", "high", "xhigh"]}}},
  "options": {"codex": {"gpt-6.1-sol": ["reasoningEffort", "serviceTier"]}},
  "plans": {"codex": "ChatGPT Pro"}
}
```

- `efforts` (optional) gives each model's effort option: its option id and the values it offers (see Model options). `options` (optional) lists each model's option ids, which decide the modes it takes (see Modes). `plans` (optional) names the subscription a plan harness is signed in with, at most 64 characters, sent in the machine snapshot. For each, the first source to name a model (or a harness) wins.

- `providers` is accepted for `harnesses` and `provider` for `harness`, so feeds that name the plan's provider work unchanged. A name matches a harness by id or alias.
- A window id may carry an `@account` suffix; matching uses the part before `@`. `kind` is `session` or `weekly`. An optional `model` names the family the window is limited to (see Pool state), and an optional `fetchedAt` when the window was read earlier than its entry; such a window is unknown once that is older than `fresh_seconds`.
- Sources merge in order: the first entry for a harness wins; model lists append without duplicates. A built-in reader for a harness an earlier source already gave a reading is not run (for `codex`, which also lists models, only once an earlier source listed its models too), so it neither costs a probe nor warns.
- `http` and `command` replies are cached in `$XDG_CACHE_HOME/cedr/readings-<hash>.json` for `cache_seconds`. A failed fetch prints a warning to stderr and uses the last cache, whose readings then age into `unknown`; with no cache the harness has no reading. Replies over 256 KiB are refused. A command has 10 seconds to exit and close its output (a descendant holding stdout open counts against it). HTTP is HTTPS only, redirects included, with certificate checks and a 5-second timeout. Failure messages name a URL by scheme and host and a command by its program name only, since paths, queries and arguments may carry tokens.
- `--readings FILE` (or `-` for stdin) replaces the configured sources and must be a readings object within the 256 KiB cap; `--models FILE` replaces the model lists with a `{"<harness>": ["<id>", ...]}` object (an orchestrator's own list).

### Built-in readers

Each reads through the vendor's own CLI or the data it hands to its user's scripts; none reads credentials or calls a vendor API itself.

- `t3`: what T3 Code last read of the plans it runs, for every plan harness at once. On a machine running T3 Code, list it first: T3 Code reads each plan from the sessions it runs and the vendors' own CLIs and SDKs (Antigravity included, whose quota Cedr cannot read itself), so it is the most current source, and the readers after it fill in only the plans it has no current reading for. It runs nothing and reads one file per plan harness (a key billed per token is skipped): `$T3CODE_HOME/caches/<instance>.json` (`$T3CODE_HOME` defaults to `~/.t3`), where `<instance>` is the harness's `t3` id (default the harness id); an id that is not a plain file name (letters, digits, `_`, `-`, `.`, not starting with `.`) is skipped. From that undocumented format, only the provider's `enabled`, `driver`, `models[].slug` and `usageLimits` are read: `checkedAt` becomes `fetchedAt`; each of `windows` with a finite, non-negative `usedPercent` becomes a window with T3's `id`, `kind` (`session` or `weekly`, else by `windowDurationMins`, 300 or less is a session), `percent`, `resetsAt` and `windowMinutes`. Visible model slugs become the harness's model list; each model's select option `effort` or `reasoningEffort` (or the harness's `effort_option`) becomes its entry in `efforts`, and an `auth.label` of the form `<plan> Subscription` the harness's `plans` entry. Models, efforts and plans come through even when the plan's usage reading does not. A plan gets no entry, so the next source supplies it, when it has no cache, is disabled in T3 Code, its limits are missing, `unavailable` or in `error`, or `checkedAt` is older than the harness's `fresh_seconds`; a cache that is not JSON of that shape (or over 4 MiB) adds a warning. By driver:
  - `claudeAgent`: `seven_day_<family>` (other than `seven_day`) is limited to `model` `<family>`, `_` read as `-` (`seven_day_fable` is `fable`).
  - `grok`: `subscription` becomes `weekly`, the `grok` reader's id.
  - `antigravity`: `gemini-argon*` is limited to `argon`; each `3p-*` window (the shared pool for the other vendors' models Antigravity offers) becomes one window per family of the offered models without `gemini` in their id, `<id>-<family>` limited to that family (`3p-5h-claude`, `3p-5h-gpt`), and is dropped without a model list; the `gemini-*` windows carry no `model`, so they are shared whenever another window is scoped (as in Antigravity readings), and placed by the usual inference when none is (Pool state). At most 64 windows per plan and 16 families are read. `fetchedAt` keeps T3's milliseconds, and freshness is judged to the millisecond as the pool judges it.
- `codex`: runs `codex app-server` (from `PATH`), sends `initialize`, then `account/rateLimits/read` and `model/list`, and closes it within the 10-second command deadline. Each window of `rateLimits` (`primary`, `secondary`) becomes a window with that id: `percent` from `usedPercent`, `resetsAt` from the epoch seconds, `kind` session when `windowDurationMins` is 300 or less, else weekly. Visible model ids from `model/list` become the harness's model list. Cached like `command`.
- `muse`: runs `muse usage --json` with `MUSE_NO_AUTO_UPDATE=1` (so a probe never replaces the installed CLI). Its undocumented `schemaVersion` 1 reply gives `allowance.window` (session) and `allowance.weekly` with `usedPercent` and `resetsAtMs`; no allowance yet (before a window's first turn) or another format is an error, so the plan reads as unknown, never as unused. Cached like `command`.
- `grok`: runs `grok agent stdio` with `GROK_DISABLE_AUTOUPDATER=1` (so a probe never replaces the installed CLI), sends ACP `initialize` and the undocumented `_x.ai/billing` method (no session and no model turn), and closes it within the 10-second command deadline. A `config.currentPeriod` of type `USAGE_PERIOD_TYPE_WEEKLY` with valid `start` and `end` and a finite, non-negative `config.creditUsagePercent` becomes the window `weekly` (kind weekly, `resetsAt` from `end`). No period yet, another period type, a refusal or an invalid value is an error, so the plan reads as unknown, never as unused. The pool is shared with the vendor's other products, so the percent can rise with no Grok turn. Models come from `models` in the harness config or `--models`. Cached like `command`.
- `claude-statusline`: the newer (by `fetchedAt`) of two readings, plus the windows only the older one has (the status line carries no model windows), each with the older one's `fetchedAt` so it ages on its own (a model window Claude Code stopped refreshing leaves that model unknown, never counted as unused), each with windows `five_hour` (session) and `seven_day` (weekly). Both go stale ten minutes after Claude Code last refreshed them, and neither exists before a Pro or Max subscriber's first response.
  - The file `cedr route statusline` last wrote (`$XDG_STATE_HOME/cedr/readings/<harness>.json`). Claude passes `rate_limits.five_hour` and `rate_limits.seven_day` (`used_percentage`, `resets_at` in epoch seconds) to its status line command; `fetchedAt` is the time of capture. `--harness` sets the harness explicitly. Otherwise an unset, empty or default `CLAUDE_CONFIG_DIR` captures for `claude`. For another directory, Cedr uses the first machine `claude-statusline` source whose `config_dir` resolves to that directory. If none matches, Cedr still prints the line and skips saving the usage. Only an interactive Claude Code renders a status line: hosts that run it through its SDK (T3 Code and other orchestrators) never call it.
  - The plan usage Claude Code caches in its own config file, `$CLAUDE_CONFIG_DIR/.claude.json` (default `~/.claude.json`), which it refreshes itself, with or without a status line. Only `cachedUsageUtilization` is read, never credentials, and nothing is sent anywhere. Its undocumented format: `fetchedAtMs` becomes `fetchedAt`; `utilization.five_hour` and `utilization.seven_day` give `utilization` (percent) and `resets_at` (RFC 3339); each `utilization.limits` entry of `kind` `weekly_scoped` with a `scope.model.display_name` becomes the weekly window `seven_day_<name>` with `model` `<family>`, where `<family>` is the name's ASCII letter and digit runs, lowercased and joined by `-`, and `<name>` the same joined by `_` (`Opus 4.5` is family `opus-4-5`, window `seven_day_opus_4_5`), from its `percent` and `resets_at`. The cache is used only when its `accountUuid` (an error when missing) equals the signed-in `oauthAccount.accountUuid`, so a signed-out Claude Code or another account's cache is no reading. A source's `config_dir` (an absolute path) names the Claude Code config directory of that harness's account, and its cache is `<config_dir>/.claude.json`, so each of several Claude accounts reads its own. A source without one can read the process's cache only when `CLAUDE_CONFIG_DIR` is unset, empty or resolves to `~/.claude`. The source must also be the only `claude-statusline` source without a `config_dir`, and the file must be unclaimed by other sources. Otherwise the source reads only its status line captures. A cache in another format is an error.
  - A capture that fails is an error only when there is no cache reading; a cache that fails beside a capture is a warning (`... ; model windows are missing`), since only the cache has model windows. Neither one is no reading; `cedr doctor` (`route.statusline`) says why.
- Antigravity (Gemini) has no reader of its own: its plan quota is only available through its OAuth credentials, which Cedr never reads. Under T3 Code the `t3` reader supplies it; elsewhere, without a readings source, its plan is unknown, which still takes small and medium work. A tool the user trusts with those credentials can feed it through an `http`, `command` or `file` source instead (see Antigravity readings).

### Antigravity readings

The Gemini plan has a 5-hour and a weekly window shared by every Gemini model, and Argon has a weekly pool of its own. A source reports them under the harness id or one of its aliases, one window each, with the account as an optional `@` suffix:

```json
{"harnesses": [{"harness": "antigravity", "fetchedAt": "2026-11-05T23:14:47Z", "error": null, "windows": [
  {"id": "gemini-5h", "kind": "session", "percent": 0.0, "resetsAt": "2026-11-06T04:14:47Z"},
  {"id": "gemini-weekly", "kind": "weekly", "percent": 16.5, "resetsAt": "2026-11-10T00:00:00Z"},
  {"id": "gemini-argon-weekly", "kind": "weekly", "percent": 84.6, "resetsAt": "2026-11-10T00:00:00Z"}]}]}
```

The routes name the shared windows in `expect` and the Argon pool as a model window, so it limits only Argon and a Flash pick never waits on it:

```toml
[harnesses.antigravity]
expect = ["gemini-5h", "gemini-weekly"]

[model_windows.gemini-argon-weekly]
harness = "antigravity"
model = "argon"
```

The window ids are whatever the source and the routes agree on; these are the conventional ones. A window the routes do not declare as a model window applies to every model, unless the source limits it with `model` or its id names a family that only some of the offered models carry (see Pool state). A source that cannot read the quota reports `"error"` (the plan reads as unknown), never a 0% window.

## Where a reading came from

`cedr route pools --explain` tells a used-up plan from an old or missing reading. It names source kinds, ages and window ids, never a URL, a command or a path, so its output can be shared. JSON:

```json
{"sources": [{"source": "t3", "result": "read", "supplied": ["claude", "codex"]}, {"source": "codex", "result": "covered", "supplied": []}],
 "plans": [{"harness": "claude", "state": "ready", "summary": "claude s12% w40%", "source": "t3", "served": "read",
            "fetched_at": "2026-12-22T18:00:00Z", "age_seconds": 41, "fresh_seconds": 600, "error": false,
            "windows": [{"window": "seven_day", "family": null, "percent": 40.0, "resets_at": "2026-12-26T18:00:00Z",
                         "fetched_at": "2026-12-22T18:00:00Z", "age_seconds": 41, "state": "ready", "reason": null}],
            "missing": []}]}
```

- `sources` lists the `[[readings]]` sources in order, each by its `kind`. `result` is `read`, `cached` (reused within `cache_seconds`), `fallback` (the read failed, so the last cached copy was used), `covered` (not read, since an earlier source read its plan) or `failed`. `supplied` names the plans whose reading it gave: the first source to name a plan wins. `--readings` is one source, `override`.
- Each harness has one row in `plans`. `source` and `served` (`read`, `cached` or `fallback`) say where its reading came from, null without one. The reading counts for `fresh_seconds`; after that the plan is `unknown`. `error` is true when the source said it could not read the plan.
- A window's `family` is the model family it is limited to. Its age is its own when it was read earlier than the rest. `reason` says why its state is `unknown`: `stale`, `no percent` or `past its reset`. `reader` appears for `claude-statusline`, which merges two: `statusline` (the capture) or `usage-cache` (Claude Code's own cache).
- `missing` lists windows the config expects, in `expect` or `[model_windows]`, that the reading lacks.

## Machine checks

An org's shared routes assume every member has the same plans; each machine checks that for itself, every time it builds pools (`pick`, `pools`, `council plan`, the sync snapshot):

- **Absent**: a harness listed in `[machine] skip`, or with a `command` that is not an executable file (an absolute path) or not found in any `PATH` directory, is `absent` on this machine, whatever its readings say. Summary `<harness> skipped on this machine` or `<harness> not installed (<command>)`. Nothing is run to check.
- **Run by T3 Code**: T3 Code runs some agents itself (Antigravity among them) with no program on `PATH`, giving each provider instance a home of its own at `$T3CODE_HOME/userdata/providers/<driver>/<SHA-256 of the instance id, lowercase hex>/` (`$T3CODE_HOME` defaults to `~/.t3`). A harness whose `command` is not found is still present when such a directory exists for its T3 instance id (`t3`, default the harness id), under any driver. A `skip` still makes it absent. The directory outlives a provider removed from T3 Code; `skip` it on a machine that no longer has it.
- **T3 Code's view**: on a machine whose readings include the `t3` source, T3 Code's provider cache for a plan harness's instance, when checked in the last hour (T3 Code refreshes it while it runs), decides further: disabled in T3 Code is absent (`<harness> disabled in T3 Code`), signed out (`auth.status` `unauthenticated`; no status or `unknown` is not signed out) is absent (`<harness> signed out in T3 Code`), and `installed` true makes a harness whose `command` is not found present. An older cache, or a machine without the `t3` source, is not consulted.
- **Stale machine file**: a harness with `billing = "plan"` and a `reader` hint, not absent, is stale when the local file has no `[[readings]]` source of that kind for it and the merged readings have no entry for it (so an `http`, `file` or `command` feed that covers it is enough). It means the routes gained a plan after this machine was set up. Each stale harness adds the warning `this machine has no <reader> usage reader for <harness>, which the routes expect: rerun "Set up this machine" in the app, or add [[readings]] kind = "<reader>", harness = "<harness>"` to stderr and to a pick's `warnings`. The harness keeps routing as `unknown`; the warning is the only change.

## Grants

Vendors gate cyber capability by account: the same model may take security work on one account and refuse it, or answer through a weaker model, on another. A grant is this machine's statement that a harness's account holds such access. Like `skip`, it is a fact of the machine, so `[machine] grants` is read only from the trusted user file (or `--config` and `$CEDR_ROUTES`); a repository file's `[machine]` is ignored with a warning, as for `skip`, and a pulled shared file with `[machine]` is refused (see Sync, Pull).

| Grant | Covers |
|---|---|
| `cyber.defense` | Vulnerability analysis and triage, secure fixes, threat models, detections and other defensive security work |
| `cyber.offense` | Authorized penetration testing, red teaming and proof-of-concept exploits |

`cyber.offense` does not imply `cyber.defense`; a machine lists every grant it holds. Cedr never checks a grant by sending a model a request, and never calls an account verified: a grant is what the user declared.

- **Candidates**: a candidate with `requires` is eligible only when its harness holds every grant listed. Otherwise it is skipped as `<harness>=ungranted:<grant>` (the first missing grant, in the order listed), before its pool state is read, and it counts as skipped for the reason and `fallback`.
- **Routes**: a route with `requires` gates `self`. When the walk reaches `self`, or ends with no delegate, and the orchestrator's harness (see Route tag) lacks a listed grant, or no orchestrator is set, the work is neither delegated nor kept: the pick stops with reason `no granted delegate: <skipped>`, `"stop": true`, `"delegates": []`, and exit 4. The orchestrator should tell the user and wait, not attempt the work. A route without `requires` never stops.
- **Options**: when a pick's delegate has `requires`, the harness's `grant_options` for each required grant (in order, later keys winning) are merged into its T3 target's `options`, after effort and modes. A Codex harness uses `grant_options = { "cyber.defense" = { cyberAccessProgram = "daybreak_blue" }, "cyber.offense" = { cyberAccessProgram = "daybreak_red" } }`, the access programs Codex's `--cyber-access-program` takes; harnesses whose access follows the account need none.
- **Refusals**: a delegate whose work a vendor's safeguards declined or rerouted to another model gets the verdict `refused` (see History and verdicts). Re-pick only among granted candidates; a refusal is not a reason to try an ungranted model with the same request.

`cedr route grants [--format text|json]` lists each harness's grants: text `<harness> <grant>, <grant>` (or `<harness> none`), JSON `[{"harness", "grants"}]` for every defined harness, sorted by harness. `cedr route grant <harness> <grant>` and `cedr route revoke <harness> <grant>` edit `[machine] grants` in the trusted user file (never a repository file, and also when `[sync] routes = "org"`, since grants are the machine's), keeping its comments and layout, and print `<path>: <harness> <granted|revoked> <grant>`. Granting a grant already held, or revoking one not held, changes nothing and exits 0. An unknown grant or harness exits 2.

## Pool state

For a harness and model, over every window that applies to the model (shared windows plus `model_windows` whose `model` is in the id):

| State | Condition |
|---|---|
| absent | the machine check above; nothing else is read |
| unknown | no reading, a reading with an error, `fetchedAt` older than `fresh_seconds`, an expected window missing, or a window without a percent, past its reset, or with its own `fetchedAt` older than `fresh_seconds` |
| out | any window at its out threshold or more (`session_out` for session windows, else `weekly_out`) |
| conserve | any window at its conserve threshold or more (`session_conserve` for session windows, else `weekly_conserve`) |
| ready | otherwise |

A harness with `billing = "api"` has no windows: it is always ready, with the summary `<harness> api key` and no use.

The worst state wins in the order ready < unknown < conserve < out; absent overrides all of them. A pool's use is the highest percent across its usable windows, and none when the state is unknown. The summary is `<harness> s5% w33%` (`s` session, `w` weekly, the family name for model windows, followed by `:` when it ends in a digit as in `opus-4-5:7%`, `?` for an unusable window), plus `missing <ids>`, or `<harness> no reading`, `probe error`, `stale`. For example `claude s39% w45% fable2%` for a Fable model, and `claude s39% w45%` for the others.

A model window is one that applies only to some of the harness's models, and its family is the name those models share:

- A window named in `[model_windows]` applies to models whose id contains its `model`, which is its family. Throughout, a family ending in a digit must not run on into a longer version: `opus-4` matches `claude-opus-4` but not `claude-opus-4-5`.
- A window the config does not name and `expect` does not list, with a `model` from its source, applies to models whose id contains that `model`, which is its family.
- A model name that no model list resolved and that does not end in a digit is a bare family name (`opus`, often the orchestrator's), which a pick may run in any of its versions: every model window of that family's versions (`opus-4-5`, the family name, `-`, then a version number) applies to it as well. `opus-4` and `sonnet` still take only their own.
- Otherwise, when no window of the reading carries a `model` (a source that scopes some windows has said which), such a window is a model window when exactly one word of its id (split on `_` and `-`) is a family word (see Model resolution) of some, but not all, of the harness's offered models: `seven_day_fable` with `claude-opus-5-5` and `claude-fable-5-1` is family `fable`. It applies to models whose id contains that word. Any other window applies to every model.

## Model resolution

An id the readings list for the harness is kept as named. Otherwise the name is a family: model ids split on `-` into words and version numbers (`gpt-6.1-sol` is words `gpt sol`, version 6.1); the family matches ids whose words end with the name's words, and the newest version wins. No list, no match, or a name matching more than one family resolves to nothing (`unresolved`).

## Model options

When the readings list a model's effort option (`efforts`; the `t3` reader takes them from T3 Code), a pick uses it:

- An effort the model does not offer becomes the highest it offers below it, on the ladder `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra`, `ultrathink`, `persistent`, or else the lowest it offers; an effort off the ladder is kept. The delegate's `effort`, its tag and its T3 target carry the effort used, and its reason gains ` (<effort asked> not offered)`.
- The T3 target's option id is the harness's `effort_option`, or with none set, the model's own (so a harness whose routes name none still gets its effort through T3 Code).
- A model no source lists efforts for keeps the effort as given.

The top of the ladder holds efforts that change how long a model works rather than how hard it thinks: Claude's `ultrathink` and Codex's `persistent`, which works on one request for hours. A route names them like any other effort; a model without one falls to the highest effort it offers below it.

## Modes

A mode turns on a capability a vendor offers as a switch beside effort, such as Claude's Ultracode, which runs the work as multi-agent orchestration. A harness defines each mode it takes in `mode_options`: the mode name (lowercase letters, digits and `-`, starting with a letter, at most 32 characters) and the T3 target options it sets, each a boolean or a string. A candidate asks for modes with `modes = ["<mode>", ...]`.

- **Validation**: `modes` must be nonempty, is not allowed on `self`, names no mode twice, and names only modes its target's harness defines; a `mode_options` entry needs a valid name and at least one option.
- **Picks**: a delegate takes each mode its harness defines when the model offers every option the mode sets. The readings' `options` say what a model offers (the `t3` reader takes them from T3 Code); a model no source lists options for is taken to offer them. A mode the harness lacks (a shared seat on another plan) or the model lacks is dropped, and the reason gains ` (<mode> not offered)`. The options merge into the T3 target after effort and before grant options; the delegate's `modes` lists the modes taken, and its tag shows each as ` +<mode>` after the effort.
- **Councils**: a member keeps its seat's modes, as it keeps its effort.
- `cedr route add --modes <mode>,<mode>` sets a candidate's modes; `--modes ''` removes them. `cedr route manual` takes no modes.

## Preview versions

A family's newest offered version is in preview when `[evaluation] models` is non-empty, `preview` is not `use`, and the list has no `<harness>/<id>` entry for it (the harness by id or alias). Evaluation is what promotes a version: the re-evaluation adds it to `models` once its trial verdicts warrant it.

- `hold`: the family resolves to its newest version that `models` lists and the harness offers.
- `trial` (the default): as `hold`, except a `small` pick resolves to the preview version, so it collects verdicts on low-risk work before an evaluation lists it.
- When the harness offers no listed version of the family, the preview version is used for every size.
- An exact id in a route (one the model list holds) and `manual` targets are never in preview.

## Pick

`pick(route, size, avoid)` walks the tiers in order:

1. A route whose product is switched off keeps the work, with that as the reason ([switches.md](switches.md)). So does a disabled route (`disabled`), unless the route's `requires` names a grant the orchestrator lacks: then the pick stops (see Grants) with that reason followed by `; the orchestrator lacks the grants this work needs`. A `self` tier ends the walk, unless the route's `requires` stops it.
2. A candidate whose `sizes` leaves out this size is not part of this pick, and counts for nothing below. Each other candidate: skipped as `<harness>=avoided` when avoided, `=paused` when its harness is paused, `=cooling` while it rests (see Accounts), `=ungranted:<grant>` when its harness lacks a grant it requires, `=unresolved` when its model does not resolve, `=excluded` when the harness lists the model in `exclude_models`, `=<state>` when not eligible. Eligible: ready always; conserve for `conserve_sizes`; unknown for `unknown_sizes`; out and absent never.
3. Council routes take eligible regular members, then fill vacancies with configured spares, with reason `council` (see [council.md](council.md)). Paused, cooling and excluded members are skipped like any other; strategies and affinity do not apply.
4. Otherwise eligible candidates whose harnesses share an account group are narrowed to one harness per group (see Accounts), and then the tier's candidates are ranked: ready plans, then API keys (so plan headroom is used before per-token spend), then plans whose state is unknown, then conserving ones; within each, the lowest use wins (unknown use last). Reason: `fallback:<skipped,...>` when anything was skipped so far; `balanced:<winner use>` plus `<<other>=<use>,...` when the tier has more than one candidate; else `primary`. Use shows as `N%`, `?` when unknown, or `key` for an API key.
5. No delegate: on a route whose `requires` the orchestrator lacks, the stop in Grants; otherwise reason `no eligible delegate: <skipped>`, `no candidate for <size> work` when nothing was skipped and `sizes` emptied a tier, or `orchestrator-only route`.
6. A delegate whose model resolved to a preview version has ` (preview)` appended to its reason and `"preview": true`; every other delegate has `"preview": false`. A delegate whose effort was lowered to one its model offers has ` (<effort asked> not offered)` appended after that (see Model options).

## Waiting for a plan

`cedr route wait <route>` returns when a pick for that route and size would delegate: at once when a plan has room now, otherwise it reads the plans again every `--interval` seconds (default 60, from 10, or from 1 when `--readings` names a file, to 3600) until one does. A council route waits for its quorum. It never picks, so it records nothing and `--avoid` starts no rest; run `cedr route pick` when it returns:

```sh
cedr route wait code.impl --timeout 6h && cedr route pick code.impl --format t3
```

While it waits, stderr names the plans that could take the work, why each cannot now, and when one should have room: the latest reset among the windows that refuse the work, or the end of a rest. That time is an estimate, and no time is given when no current reading has one. `--timeout` (such as `30m` or `2h`) ends the wait, and `--check` answers without waiting. Only the first reading can fail the command; a later failure is a warning. It ends at once when waiting cannot help, because every plan is paused, avoided, ungranted, excluded or absent, or the route is off or keeps its work.

Stdout has one line, `ready: <route> -> <target>`, or why there is no room. `--format json` prints `{"route", "ready", "targets", "waiting": [{"target", "state", "until"}], "next", "reason", "stop"}`, with null times when unknown and `reason` set only when waiting cannot help. Exit codes: 0 room, 1 no room, 2 usage, config or I/O error, 4 stop (see Grants).

It is not an MCP tool, since a tool call should return at once; an agent runs the command in the background, or reads the resets with `monitor_limits`.

## Accounts

Several plans of one vendor are separate harnesses, and a tier already balances them by plan use. `account` groups them, and a group's strategy decides which one a pick takes, before the tier is ranked across groups. Cedr only chooses: it holds no credentials, and each official client runs the work on its own account.

| Strategy | The group's harness |
|---|---|
| `balanced` | No narrowing: every account competes on use, as before (default) |
| `fill-first` | The ready account with the highest `priority`; a tie goes to the earlier candidate in the route |
| `round-robin` | The ready account picked least recently in this machine's history, one never picked first |
| `weighted` | The ready account with the least work per `weight`, counted as below; a tie goes to the better ranked |
| `headroom` | The ready account with the most room: percent points left before its nearest stop, times `weight`. Set `weight` to the plan's size (20 for a plan 20 times the base one), so half of a large plan counts for more than most of a small one |
| `soonest-reset` | The ready account whose weekly window resets first, so its room is used before it is lost. A plan without a weekly window goes by its session window, and one without a reset time comes last |

**Weighing.** `weigh_by` says what `weighted` holds against each account's `weight`; weights of 70 and 30 aim for a 70/30 split of it:

- `picks`: picks on this machine in the last `weigh_over`, each counting one.
- `size`: the same picks by work size, where small counts 1, medium 3 and large 9.
- `use`: the plan's own use now, as `balanced` reads it. Every machine and app on the account shares that figure, so the split holds across machines, and `weigh_over` does not apply.

`cedr route accounts` shows each group of two or more plans: its strategy and weighing, and each plan's state, weight, share of the total weight, priority, counted picks and reset. JSON: `[{"group", "strategy", "weigh_by", "weigh_over", "accounts": [{"harness", "paused", "state", "use", "room", "resets_at", "priority", "weight", "share_pct", "picks"}]}]`, where `room` is the percent points before the nearest stop, `use`, `room` and `resets_at` are null when unknown, and a paused plan has a `share_pct` of 0. With `--strategy`, `--weigh-by` or `--weigh-over` it sets those keys for `--group`, or in `[accounts]` without one; `--weight` and `--priority` (`<harness>=<n>`, repeatable) set a plan's. These are edits like those in Editing.

Grants are checked first: a group narrows only among accounts that hold every grant the work requires, so neither a strategy nor a session binding sends gated work to an account without the access. When no account in the group is ready, every strategy keeps the best ranked. Each strategy applies to a group with two or more eligible harnesses; a narrowing that chose among them appends ` (<strategy> <group>)` to the reason, such as `balanced:12% (fill-first claude)`. The group's `[accounts.groups.<group>] strategy` wins over `[accounts] strategy`. Pick history counts every recorded pick of the harness, whatever its route.

**Cooldown.** With `cooldown` set, each harness a pick or a council plan names in `avoid` rests until now plus `cooldown`. Later picks skip it as `<harness>=cooling`, and `cedr route pools` shows `(cooling until <time>)` (JSON: `cooling_until`, written only while resting). `cedr route uncool <harness>` (MCP `route_uncool`) ends a rest early. A pick recorded with `--no-record` sets no rest.

**Affinity.** A pick takes an optional session key (`--session-key`, MCP `session`: one line, 1 to 128 characters). With `affinity` set, a later pick with the same key inside the window keeps the account the first one chose in that group, when that harness is eligible in the tier being picked, instead of the group's strategy, and appends ` (affinity)` to the reason. Otherwise it picks as usual and starts a new window on the account chosen. The window runs from the pick that started it and keeps one binding per key and group, so a session that uses several vendors stays on each. Council picks neither use nor set a binding.

A council seat can be shared by several plans of one group with `share` (council.md, Shared seats): the group's strategy chooses among the plans that can take the seat. For quorum warnings and spare selection, Council uses a harness's `account` group as its vendor when set. Otherwise it uses the harness id with any `-api` suffix removed.

Cooldowns and bindings live in `$XDG_STATE_HOME/cedr/route-accounts.json` and are never synced. Turning `cooldown` or `affinity` off makes picks ignore what the file still holds.

`manual(<harness>/<model>, effort)` tags a model the user named: a known id is kept, a family resolves to its newest version, an unknown name with no model list is kept as named, and an unknown name with a model list is an error. Reason `user-named`.

## Starter routes

`cedr route init [--harness H]... [--orchestrator H/MODEL] [--config PATH] [--dry-run] [--format text|json]` prepares a version 1 file offline. It uses the machine checks above to find agents unless you supply one or more `--harness` flags. The first selected harness in the table is the default orchestrator. An explicit orchestrator must name a selected harness and a model family or id.

| Harness | Strong family | Lower-cost family |
| --- | --- | --- |
| `claude` | `opus` | `sonnet` |
| `codex` | `astra` | `sol` |
| `antigravity` | `neon` | `flash` |
| `grok` | `grok` | `build-fast` |
| `muse` | `wonder` | `ember` |

The starter includes local readers where available, T3 Code readings, and fallback model ids for family resolution when a reader does not supply models. `review.code` tries strong models from the other vendors. `code.impl` tries lower-cost models on small and medium work before trying strong models. `research.gather` tries lower-cost models. All three fall back to `self`. With at least two harnesses, `review.council` includes one strong model from each vendor.

The destination is `--config PATH` or the user file, regardless of repository config or `CEDR_ROUTES`. A write creates the parent directory if needed and refuses any existing entry at the destination. Use `cedr route add` or edit that file to change existing routes. Dry run renders the file without writing it, even if the destination exists. In text mode the preview goes to stdout. In JSON mode it goes to stderr and stdout contains `{"path","written","harnesses","orchestrator","routes"}`: the destination, a boolean, a list of harness ids, an object with `harness` and `model`, and a list of route ids. Exit 0 means the file was written or previewed. Exit 2 means invalid input, no detected harnesses, an existing destination during a write, or an I/O error.

## Editing

`thresholds`, `accounts`, `add`, `remove`, `enable` and `disable` edit the `routes.toml` in use, keeping its comments, layout and file mode, and print `<path>: <change> (rules <old> -> <new>)`. The result must validate before anything is written, so a refused edit leaves the file as it was; a refused edit exits 2, and so does any unknown route, harness, key or candidate.

- `--set` takes a number, or for `conserve_sizes` and `unknown_sizes` a comma-separated list of sizes (empty for none). `--unset` falls back to the next layer. Without `--harness` or `--route` the layer is `[thresholds]`.
- `add` puts a new candidate before a final `self`, or last; `--at N` is a 1-based position, and moves an existing one; past the end, it stops before a final `self`, since nothing after `self` can be picked. On an existing candidate only the options given change. A `[[routes.<id>.candidates]]` list is rewritten as an inline array, dropping its comments.
- A file with `[sync] routes = "org"` refuses these edits, since its routes come from the org: change them where the org keeps them.
- Creating and deleting routes is done in the file.

The MCP server exposes `route_show`, `route_models` and `route_grants` but no editing: which plans, models and grants an agent may use is the user's decision, not the agent's.

## Cascade

A route with `judge` is a cascade: its delegate drafts, a cheaper second delegate judges the draft, and work the judge does not accept goes to a stronger route or back to the orchestrator. Cedr starts no agent, so the orchestrator runs each step:

1. Pick the route and start its delegate as usual.
2. Pick the `judge` route and start the judge with the draft's brief, its acceptance checks and the draft's result (diff, report, check output). The judge replies with a first line of `ACCEPT` or `ESCALATE: <reason>` and nothing else changes: a judge never edits.
3. On `ACCEPT` the orchestrator verifies as it would any delegate. On `ESCALATE` it records the draft's verdict as `rejected` with the note `judge: <reason>`, then picks the `escalate` route (or keeps the work when there is none) and briefs it with the original brief, the judge's reason and the draft's checkpoint.
4. The judge's own pick gets a verdict too: `accepted` when the orchestrator agrees with its call, `rejected` when it does not. These verdicts are how a judge earns or loses its place.

The judge's pick is made with `--judges <draft pick id>` and the escalation's with `--escalates <draft pick id>`, so history links all three (see History). Either flag fails (exit 2) when the draft id is not in this machine's history, or when the route picked is not the draft route's `judge` (for `--judges`) or `escalate` (for `--escalates`) in the config in use.

A judge route is an ordinary route (role `review` is usual); it may not be a cascade itself.

## Route tag

```
[route review.code -> codex/gpt-6.1-sol high | primary | codex w4%; claude s5% w33% | rules 8ff065e | pick p-1a2b3c4d5e6f]
```

Route, target and effort, reason, the delegate's pool summary, the orchestrator's pool summary (omitted with its `; ` when no orchestrator is set), the rules hash, and the pick id.

Who delegates is usually a fact of the machine rather than of shared routes, so a machine's own `[orchestrator]` applies over shared routes (`[sync] routes = "org"`); a repository routes file may still set its own, and takes the machine's only when it sets none. One naming a harness those routes do not define is a warning, and theirs (or none) is used. With no orchestrator anywhere, picks still work and say so only through `"orchestrator": null`; `cedr doctor` (`route.orchestrator`) warns instead, since a warning on every pick would repeat what is a one-time setup step. `route import` always sets one. Each delegate gets its own pick id: `p-` and 12 lowercase hex characters.

## Commands

All take `--config PATH`; picks also take `--readings`, `--models`, `--no-record`. Exit codes: 0 delegate to the printed target, 1 keep the work, 2 usage, config or I/O error, 4 stop: the route needs a grant that no eligible delegate and not the orchestrator holds (see Grants).

| Command | Does |
|---|---|
| `cedr route init` | Generate a starter routes file for the agents on this machine |
| `cedr route pick <route> [--size small\|medium\|large] [--avoid H]... [--session-key KEY] [--judges P \| --escalates P] [--format text\|json\|t3]` | Pick and record; `--judges`/`--escalates` link a cascade's judge or escalation to its draft pick `P`; `--session-key` keeps a session on its account (see Accounts) |
| `cedr route wait <route> [--size S] [--avoid H]... [--check \| [--timeout T] [--interval SECONDS]] [--readings F] [--models F] [--format text\|json]` | Return once a pick would delegate, or with `--check` say when one should (see Waiting for a plan); records nothing |
| `cedr route uncool <harness>` | End the rest a pick's `--avoid` started; prints `<harness>: rest ended` or `<harness>: not resting` (exit 2 for a harness the routes do not define) |
| `cedr route manual <harness>/<model> [--effort E] [--format ...]` | Tag a named model and record |
| `cedr route pools [--explain] [--format text\|json]` | Each harness's state, plus one row per model window family a route's target uses, by its name or any offered version it stands for (an evaluation may hold a pick to an older one). `--explain` shows where each reading came from instead (see Where a reading came from) |
| `cedr route list` | Routes with their tier chains, a candidate with `requires` followed by `[requires <grant>, ...]`, a route with `requires` followed by `requires <grant>, ...`, and `judge <route> -> <escalate route or self>` after a cascade's chain |
| `cedr route show <route> [--readings F] [--models F] [--format text\|json]` | What the route would pick at each size right now, and each candidate's model, state, sizes taken and thresholds; records nothing |
| `cedr route models [--readings F] [--models F] [--format text\|json]` | The model ids each harness offers, for use in targets |
| `cedr route thresholds [--harness H] [--route R] [--set KEY=VALUE]... [--unset KEY]... [--format text\|json]` | Without `--set` or `--unset`, print the thresholds for that scope and which layer each comes from; with them, edit that layer (see Editing) |
| `cedr route accounts [--group G] [--strategy S] [--weigh-by B] [--weigh-over T] [--weight H=N]... [--priority H=N]... [--format text\|json]` | How each group's plans share work; with options, change it (see Accounts) |
| `cedr route add <route> <target> [--effort E] [--tier N] [--sizes S,S] [--modes M,M] [--at N]` | Add a candidate, or update the one with that target (see Editing) |
| `cedr route remove <route> <target>` | Remove a candidate |
| `cedr route enable <route>`, `cedr route disable <route>` | Turn a route on or off |
| `cedr route grants [--format text\|json]` | Each harness's grants on this machine (see Grants) |
| `cedr route grant <harness> <grant>`, `cedr route revoke <harness> <grant>` | Declare or withdraw a grant in the user file |
| `cedr route verdict <pick-id> accepted\|reworked\|redone\|rejected\|refused [--task ID] [--note TEXT] [--session ID]` | Record a verdict |
| `cedr route stats [--route R] [--since YYYY-MM-DD] [--format text\|json]` | Picks, verdicts, time to verdict, cascade outcomes and matched Monitor usage per route, model and preview status |
| `cedr route history [--route R] [--unjudged] [--limit N] [--format text\|json]` | The latest records, newest first (default 20, at most 500): picks with their latest verdict, and council results. `--unjudged` shows only picks without a verdict |
| `cedr route import <routing.toml>` | Print a `routes.toml` converted from a T3 Code delegation `routing.toml` (see Import) |
| `cedr route statusline [--harness <id>] [-- <command>...]` | Claude status line: capture `rate_limits` from stdin for the `claude-statusline` reader, then print a line like `claude s23% w41%`, or run `<command>` with the same stdin and print its output instead |
| `cedr route sync [--push-only\|--pull-only] [--quiet]` | Push history, pull the org's shared routes and send the machine snapshot (see Sync); `--quiet` prints only errors |
| `cedr mcp` | MCP server on stdio |

Text output of a pick: the tag, then `  <harness>/<model> role=<role>`, then `  brief starts: <prefix>` when set. A cascade route adds, after its delegates, `  cascade: judge <judge route>, escalate <escalate route or self>`. `t3` output is for orchestrators that start work through T3 Code's `delegate_task`: the tag, `  delegate_task role=<role> target=<json>` with `{"providerInstanceId", "model", "options"}` where options is `{<effort_option>: <effort>}` or `{}`, then the prefix line, then the cascade line. When the work is kept: `keep: <route> (<reason>); <orchestrator summary>` and exit 1. When the pick stops: `stop: <route> (<reason>); ask the user before doing this work` and exit 4. A council with skipped members adds `absent (report, never substitute): <skipped>`. Warnings (stale evaluation, readings failures) go to stderr, and `cedr mcp` writes them to its stderr as well.

`route show` JSON is `{"id", "work", "enabled", "council", "role", "rules", "picks", "candidates"}`. `picks` has one `{"size", "targets", "reason"}` per size: the targets a pick would choose and its reason (a delegate's, or why the work is kept). The route object adds `"requires"` (a list, empty when unset). Each candidate is `{"target", "effort", "modes", "tier", "sizes", "share", "requires", "granted", "model", "state", "summary", "takes", "thresholds"}`, where `modes` lists the modes it asks for and `share` the plans that may take a council seat (each empty when unset), `requires` is the candidate's list and `granted` whether this machine holds all of it (true when the list is empty), and: `model`, `state` and `summary` are what a `medium` pick sees, null for `self` or an unresolved model; `takes` lists the sizes it would accept now; `thresholds` is the rows described next, empty for `self`. `route thresholds` JSON is those rows: `[{"key", "value", "from"}]`, where `from` is `route harness`, `route`, `harness`, `thresholds` or `default`. `route models` JSON is `[{"harness", "models"}]`.

JSON output of a pick:

```json
{"route": "review.code", "work": "...", "role": "review", "rules": "8ff065e", "orchestrator": "claude s5% w33%",
 "delegates": [{"id": "p-1a2b3c4d5e6f", "target": "codex/gpt-6.1-sol", "harness": "codex", "model": "gpt-6.1-sol",
   "effort": "high", "state": "ready", "reason": "primary", "preview": false, "summary": "codex w4%", "tag": "[route ...]",
   "prefix": "", "t3": {"providerInstanceId": "codex", "model": "gpt-6.1-sol", "options": {"reasoningEffort": "high"}}}],
 "skipped": [], "reason": null, "off": null, "stop": false, "cascade": null, "warnings": []}
```

Each delegate also has `"requires"` (its candidate's list, empty when unset) and `"modes"` (the modes it takes, see Modes), and its `t3.options` carries those modes' `mode_options` and any `grant_options` (see Grants). `stop` is true only for the stop in Grants, where `reason` says why and `delegates` is empty.

`off` names the product a person switched off, `route` or `council`, when that is why there is no delegate ([switches.md](switches.md)), and is null otherwise.

`cascade` is `{"judge": "<route>", "escalate": "<route>" | null}` on a cascade route (null escalate: the orchestrator takes escalated work) and null otherwise, including when the work is kept.

`warnings` repeats the stale-evaluation and readings-source warnings, so an orchestrator calling over MCP sees them too.

## History and verdicts

Append-only JSON lines in `$XDG_STATE_HOME/cedr/route-history.jsonl` (default `~/.local/state/cedr/`), one line per write:

```json
{"type": "pick", "id": "p-...", "at": "2026-10-29T01:40:00Z", "route": "review.code", "rules": "8ff065e", "target": "codex/gpt-6.1-sol", "effort": "high", "reason": "primary", "state": "ready", "size": "medium", "preview": true, "run": "r-...", "judges": "p-...", "escalates": "p-..."}
{"type": "verdict", "id": "p-...", "at": "...", "verdict": "accepted", "task": "...", "note": "...", "session": "s-1a2b3c4d5e6f"}
{"type": "council", "id": "c-...", "at": "...", "route": "review.council", "run": "r-...", "round": 1, "rounds": 1, "gate": "block", "next": "revise", "quorum": 2, "block": "P1", "reviewers": ["codex/gpt-6.1-sol", "claude/claude-opus-5-5"], "groups": {"P0": 0, "P1": 1, "P2": 0, "P3": 2}, "findings": {"codex/gpt-6.1-sol": 2, "claude/claude-opus-5-5": 1}}
```

- `preview`, `run`, `judges` and `escalates` are written only when set. `council` is written, as `true`, only on the member picks of a council.
- A run ties picks that belong together: `r-` and 12 lowercase hex characters. Each pick on a cascade route starts a run; its judge and escalation picks carry the draft's run plus `judges` or `escalates` with the draft's id. Every member pick of one `cedr council plan` shares a new run.
- A `council` record is written by `cedr council merge` (council.md, Record): `id` is `c-` and 12 lowercase hex characters, `run` the plan's run or null, `route` the council route or null, `groups` the merged groups per severity, `findings` the findings each reviewer reported (zero included). It holds counts only, never files, lines or claims.
- `verdict` is `accepted`, `reworked`, `redone`, `rejected` or `refused`. `refused` means a vendor's safeguards declined the work or answered through another model; it counts like `rejected` for the accepted percent (a verdict recorded, not accepted).
- A verdict needs a recorded pick id; the latest verdict for an id counts. Notes are one line of at most 120 characters. History holds no briefs, prompts, code or credentials.
- `--session` explicitly links the latest verdict to a local Monitor session. Pass a stored `s-` id (12 hex digits) or a native session id. Route hashes native ids using the pick’s harness and [Monitor’s session id format](monitor.md#sources). Only the stored id is written. The session field is omitted when unset and stays local during Route sync.
- `stats` groups picks by route, target and preview status (a preview version's trial cell is its own row), counting picks made on or after `--since` when given, and reports picks, each verdict count, verdicts recorded, accepted percent (accepted over verdicts recorded), and `median_minutes`: the median time from pick to its latest verdict, rounded to 0.1, null without verdicts. A cell with fewer than 10 verdicts is marked provisional. Rows of a cascade route add `judged` (its picks some judge pick names in `judges`) and `escalated` (its picks some escalation pick names in `escalates`); other rows have both null. JSON rows: `{"route", "target", "preview", "picks", "accepted", "reworked", "redone", "rejected", "refused", "verdicts", "accepted_pct", "median_minutes", "provisional", "judged", "escalated"}`; text marks a preview row ` (preview)` after the target.
- Stats also read the existing local Monitor store. An explicit session matches by harness and id. Otherwise, a verdict matches only when exactly one session for that harness used the pick’s model and has its first recorded response between the pick and the verdict, inclusive. A missing or ambiguous match contributes no usage. Stats use the whole matched session for each matched pick.
- Each stats JSON row adds `matched_picks`, `tokens`, `cost_usd` and `cost_per_accepted_usd`. Tokens sum recorded input, cache reads and writes, and output. Cost uses [Monitor’s API-equivalent prices](monitor.md#pricing). Tokens and cost are null without a match. Cost per accepted task divides the cost of all matched picks in the row by its matched `accepted` plus matched `reworked` picks, or is null when neither matched. The verdict counts and accepted percent keep their original meanings. Text adds a usage table when at least one pick matched.
- `history --unjudged` applies the route and limit to picks without a verdict, newest first. Council and Compare can record the first verdict through [Council merge](council.md#merge) or [Compare run](compare.md#commands).
- `history` JSON is a list of `{"type": "pick", ...the pick record..., "verdict": <latest verdict record without type and id, or null>}` and `{"type": "council", ...the council record...}`; text prints one line per record: `<at> <route> -> <target> <effort> <verdict or "-"> <id>` for picks and `<at> <route> council <gate> review <round> of <rounds + 1 or unlimited> <id>` for council results (JSON keeps `round`, the review, and `rounds`, the revisions allowed).

## Import

`cedr route import <path>` reads a T3 Code delegation `routing.toml` (providers named by T3 provider id, `[families]` for model windows) and prints the equivalent `routes.toml` (version 1) on stdout, exit 0, or exits 2 naming the first thing it cannot convert. The output validates as any config does. Mapping:

- `[providers.X]` becomes `[harnesses.<id>]` with the same `expect`, where `<id>` is `claude` for `claudeAgent` (with `t3 = "claudeAgent"` and `aliases = ["claudeAgent"]`) and `X` otherwise; `effort_option` is `effort` for claude, `reasoningEffort` for `codex`, `muse` and `grok`, none for `antigravity`, whose `brief_prefix` is `Load the workstation-rules skill first`.
- `[families]` entries become `[model_windows]` with the provider mapped the same way; `[thresholds]` and `[evaluation]` copy as they are; `[orchestrator]` is `harness = "claude"`, `model = "opus"`.
- Every route copies `work`, `enabled`, `role`, `council`, `quorum`, `block`, `rounds`, `judge`, `escalate` and its candidates (`target` with `claudeAgent/` rewritten to `claude/`, `effort`, `tier`). Any other key in the source is an error, so a source field the import does not know about is never dropped silently.

## Sync

Sync destinations and machine settings come from `--config`, `$CEDR_ROUTES`, or the user file, never an automatically discovered repository file. The same boundary applies to Guard/Sync/Compare pushes, automatic sync and doctor.

`cedr route sync` talks to the cedr.dev app API (`[sync] url`, default `https://api.cedr.dev/v1`; plain `http://` only for `localhost` during development) with a personal API key from `$CEDR_API_KEY` or the file `$XDG_CONFIG_HOME/cedr/api-key` (refused unless mode 600). The key never appears in output, history or errors. `[sync] org` names the organization; the key's owner must be a member.

- **Push**: history records not yet sent, in order, in batches of at most 500: `POST /route/history` with `{"org": "<slug>", "machine": "m-...", "records": [<history lines>]}`. Council records go with them, including non-null `scores` and spare assignments in `spares`; `stalled` is written only when true. `rounds` is null for unlimited; pick records optionally carry `spare_for`. These fields contain numbers and member names, never files, lines or claims. `machine` is the id in the machine snapshot below, so the app can show council results per machine; it is left out when the id cannot be read or made, and the records still sync. The reply `{"accepted": n, "skipped": n}` counts records stored and records refused (a verdict on a pick the org does not have, a malformed record, a record type the app does not know). The byte offset reached is kept in `$XDG_STATE_HOME/cedr/route-sync.json` per org and URL, and advances only after a batch is accepted, so a failed push is retried from the same record. Picks are stored once per id; a verdict replaces the pick's earlier verdict when its `at` is newer.
- **Switches**: `GET /switches?org=<slug>` reads which products the organization has switched off ([switches.md](switches.md)). Unless `--push-only`, a sync asks each time.
- Sync requests send `User-Agent: cedr/<version>`, so the app can leave out keys an older version cannot read.
- **Pull**: `GET /route/routes?org=<slug>` returns `{"org", "routes", "rules", "updatedAt", "updatedBy"}`, where `routes` is a `routes.toml` text; 404 means the org has no shared routes, and 403 with the error `plan_required` that its plan does not include them; both remove any local copy, so a pick never follows routes the org no longer shares, and neither is a failure. Any other 403 (`not_a_member`, a refused key) is a failure and keeps the copy. The text is validated, refused if it has `[[readings]]`, `[sync]` or `[machine]` (a shared file must never make members' machines run a command or fetch a URL, and what a machine has is for that machine to say), and written to `$XDG_CONFIG_HOME/cedr/org-routes/<slug>.toml`.
- **Machine snapshot**: after the pull (skipped with `--pull-only`), `PUT /route/machine` with this machine's current view, built from the routes in use and fresh readings without recording anything:

  ```json
  {"org": "acme", "machine": "m-1a2b3c4d5e6f", "name": "work-laptop", "at": "2026-10-29T18:02:11Z", "cli": "0.1.0",
   "rules": "8ff065e", "routes": "org",
   "pools": [{"harness": "codex", "family": "", "state": "ready", "summary": "codex w4%", "use": 4.0}],
   "next": [{"route": "review.code", "targets": ["codex/gpt-6.1-sol"], "reason": "primary"}],
   "stale": [{"harness": "codex", "reader": "codex"}],
   "plans": [{"harness": "claude", "plan": "Claude Max"}],
   "grants": [{"harness": "codex", "grants": ["cyber.defense"]}]}
  ```

  `machine` is `m-` and 12 lowercase hex characters, made once and kept in `$XDG_STATE_HOME/cedr/machine-id`; `name` is `[machine] name` or the host name up to its first dot, at most 64 characters. `routes` is the `[sync] routes` mode. `pools` are the rows of `cedr route pools --format json` without `cooling_until` (a rest stays on its machine), absent harnesses included. `next` has one entry per route, sorted by route id: the delegates a `medium` pick would choose now (every eligible member for a council route), or none with the reason the work is kept. `stale` lists the machine check's stale harnesses. `plans` names the subscription each plan harness is signed in with, where a readings source names one in `plans` (the `t3` reader does), sorted by harness. `grants` lists the harnesses holding at least one grant (see Grants), sorted by harness, at most 16, each with its grants sorted; it is left out when none does, so an app that predates it sees the same body. Strings are cut to the app's limits (names and route ids 64 characters, targets 128, summaries 256, reasons 512) and lists to 64 entries (16 targets, 16 stale, 16 plans), so a large local file never gets the snapshot refused. The reply is `{"ok": true}`. The snapshot is the app's view of the machine, not the sync: when it cannot be built or sent, the sync still exits 0 and prints `history synced, but the plan state was not sent: <reason>` as a warning (a background run logs it). With `routes = "org"` and no shared routes pulled there is nothing to report, so none is sent. The snapshot holds no history, briefs, code, paths or credentials, and the app keeps only the latest one per machine.
- **Automatic sync**: with `[sync]` set and `auto` not false, recording a pick or verdict and a `cedr route statusline` capture start `cedr route sync --quiet --config <the trusted machine file>` in the background (detached, stdin and stdout closed, not waited for) when the last automatic start on this machine was more than 10 minutes ago (or its time is in the future, after a clock change), kept as the modification time of `$XDG_STATE_HOME/cedr/route-sync-auto`. That time is checked first and touched as soon as a start is due, so a status line render costs one file check until then, and the config is read at most once a window; callers racing past the check are kept apart by the lock. The background run writes its last error, if any, to `$XDG_STATE_HOME/cedr/route-sync.log` (replaced each run, removed after a clean run), and `cedr route sync` prints that error as a warning on its next manual run. Two syncs never overlap: `cedr route sync` takes `$XDG_STATE_HOME/cedr/route-sync.lock` (created exclusively with a random nonce; a lock older than 2 minutes is taken over by renaming it away, so of two syncs taking over one stale lock only one succeeds, and a holder removes the file on exit only while it still holds its own nonce) and, when it is held, exits 0 at once under `--quiet` and 2 with `another sync is running` otherwise. A missing key or org only fails that background run; it never delays or fails the pick.
- **Using shared routes**: with `[sync] routes = "org"`, a pick reads the pulled file for everything but `[[readings]]`, `[sync]` and `[machine]`, which stay local, and `[orchestrator]`, where the local one wins (see Route tag). Without a pulled file the pick fails with an error naming `cedr route sync`. The rules hash is the org file's.
- Exit codes: 0 synced, 2 any failure (the message names the step, the HTTP status and the API's error text; never the URL's query or the key).

## MCP tools

`cedr mcp` serves on stdio. Each call reads the config afresh, so edits apply on the next call.

| Tool | Arguments | Returns |
|---|---|---|
| `route_pick` | `route`, `size?`, `avoid?`, `session?`, `models?`, `judges?`, `escalates?` | The pick JSON above |
| `route_manual` | `target`, `effort?` | The pick JSON |
| `route_verdict` | `id`, `verdict`, `task?`, `note?`, `session?` | `{"recorded": true}` |
| `route_pools` | `explain?` | Pool rows, or with `explain` the `--explain` JSON |
| `route_grants` | none | The JSON of `cedr route grants` |
| `route_uncool` | `harness` | `{"harness": ..., "was_resting": true\|false}`; an unknown harness is an error |
| `route_list` | none | Routes with tiers (candidates with `requires`), `requires`, and `judge` and `escalate` (null when unset) |
| `route_show` | `route` | The JSON of `cedr route show` |
| `route_models` | none | The JSON of `cedr route models` |
| `route_stats` | `route?`, `since?` | Stats rows |
| `route_history` | `route?`, `limit?`, `unjudged?` | History entries |
| `guard_lint` | `path?`, `strict?` | [Guard lint report](design.md#local-mcp-tools) |
| `guard_verify` | `path?` | [Guard verify report](design.md#local-mcp-tools) |
| `guard_outdated` | `path?`, `fail_on?` | [Guard npm update report](design.md#local-mcp-tools) |

Errors return as tool errors with the same message the CLI prints. A `route_pick` that stops (see Grants) is a tool error too, with the `stop:` line as its message, so an agent never reads its empty delegate list as keeping the work.
