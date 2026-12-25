# Changelog

Every release of the `cedr` CLI, newest first. The GitHub release notes for a version are its entry here. The design contracts are [docs/route.md](docs/route.md) (Route and the MCP server), [docs/council.md](docs/council.md) (Council), [docs/design.md](docs/design.md) (Guard), [docs/sync.md](docs/sync.md) (Sync), [docs/monitor.md](docs/monitor.md) (Monitor), [docs/compare.md](docs/compare.md) (Compare), [docs/bench.md](docs/bench.md) (Bench), [docs/doctor.md](docs/doctor.md), [docs/update.md](docs/update.md) and [docs/telemetry.md](docs/telemetry.md); the user guides are at [cedr.dev/docs](https://cedr.dev/docs).

## v0.24.0 (2026-12-25)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.24.0.png" alt="cedr v0.24.0: on and off" width="770">

**v0.24.0** · 6 changes from 1 contributor

### Highlights
**`cedr switch council off` turns a whole product off.** Route, Council, Compare and Bench each have a switch for this machine, and an organization can switch the same ones off for all of its machines. Agents are told the product is off and carry on without it, with no change to your routes or instructions. `cedr switch` shows what is off and where. See [docs/switches.md](docs/switches.md).

**Two new ways to share work between accounts.** `headroom` sends each task to the plan with the most room before its stop, counting the plan's size. `soonest-reset` uses the plan whose weekly window resets first, so its room is used before it is lost. See [docs/route.md](docs/route.md), Accounts.

**Weighted shares split more than task counts.** Set `weigh_by` to `picks`, `size` (small 1, medium 3, large 9) or `use` (the plan's own use, the same on every machine), and `weigh_over` to how far back picks count, from a minute to 30 days.

**`cedr route accounts` shows and sets how accounts share work.** It lists each plan's state, weight, share, picks and reset. For example, `cedr route accounts --group claude --strategy weighted --weight claude=70 --weight claude-work=30` sets a 70/30 split.

### Features
- **Pick JSON:** `off` names the product that is switched off (null otherwise), on `cedr route pick`, `cedr council plan` and their MCP tools.
- **Status and Doctor:** `cedr status` lists what is off, and `cedr doctor` has a `cli.switches` check.
- **Exit codes:** `cedr council run`, `cedr compare run` and `cedr bench run` exit 2 while their product is off, so CI never reads a missing council as a pass.

### Fixes
- **Hook scripts:** Guard pins hook scripts whose paths have spaces.
- **Plan use after a rest:** ending an account's rest keeps its last use reading.
- **`cedr route wait`:** the predicted reset skips windows that already take the work.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix: pin hook scripts with spaces and keep plan use when a rest ends
* fix(route): keep the windows that already take the work when predicting a reset
* feat: switch products off and share accounts by size, use or reset
* fix(route): keep side by side picks from failing on the switches file
* chore(release): product switches and account balancing in cedr 0.24.0
* style(monitor): satisfy the clippy in rust 1.101

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.23.0...v0.24.0
</details>

## v0.23.0 (2026-12-22)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.23.0.png" alt="cedr v0.23.0: live limits" width="770">

**v0.23.0** · 17 changes from 1 contributor

### Highlights
**Guard now pins agent hooks.** A hook is a command an agent runs by itself, sometimes as soon as you open a repo. `cedr guard lock` records every hook a repo sets up for its agents, with the scripts each one names, and `cedr guard verify` fails when one is added, changed or removed. `cedr guard lint` reports hooks that download code and run it (CG011). See [docs/design.md](docs/design.md), Discovery.

**`cedr route wait <route>` returns when a plan has room.** Use it to start queued work after a limit resets: `cedr route wait code.impl && cedr route pick code.impl`. `--check` says when that should be without waiting, and `--timeout` ends the wait. See [docs/route.md](docs/route.md), Waiting for a plan.

**`cedr monitor limits --cached --compact` puts every plan on one line** for tmux, a prompt or a status line: `claude 5h 62% (1h42m) | codex week 84% (2d)`. It reads what is already on your machine, so it is quick and asks no agent. See [docs/monitor.md](docs/monitor.md).

**`cedr monitor limits --watch` keeps your plan limits on screen.** It reads every plan again each minute, or every `--interval` seconds, and shows how fast each window is being used. Add `--notify` for a desktop notification when a window reaches 90% and again at 100%. Notifications work on Linux and macOS. See [docs/monitor.md](docs/monitor.md).

**`cedr route pools --explain` says where each plan reading came from.** It names the source, its age, and why a window reads `unknown`: stale, without a percent, or past its reset. The output holds no URLs, commands or paths, so you can share it. See [docs/route.md](docs/route.md), Where a reading came from.

**`cedr sync install-hook` stops drifted files before they are committed.** The git hook runs `cedr sync check` and `cedr guard verify`, offline, in repositories that use them. It never replaces a hook cedr didn't write, and `--remove` takes it out. The repository also publishes both checks for the pre-commit framework. See [docs/sync.md](docs/sync.md), Pre-commit.

**`cedr doctor --product guard` checks one product at a time.** Without `--push`, these checks need no key and never contact the hosted app. Add `--push` to check what uploads need too. See [docs/doctor.md](docs/doctor.md), One product.

### Upgrade steps
- **Guard locks:** run `cedr guard lock` and commit `.cedr/` to pin your hooks. Until then, `cedr guard verify` shows a warning (CV007) in repos with hooks, and still passes.
- **Guard lint in CI:** CG011 is an error, so a repo whose hook runs downloaded code now fails `cedr guard lint`. To accept one, allow the rule for that path in `.cedr/guard.toml`.

### Features
- **Doctor:** the summary line names the failed checks, and JSON output lists them in `failed`.
- **Council:** `cedr council stats` counts how many runs were planned, merged, reached quorum and passed, and how many are still waiting or in revision.
- **Guard:** `cedr guard push` sends how many hooks each agent has per event, never their commands.
- **Guard:** `cedr guard push --updates` sends how many changes of each kind an update makes. It sends counts only, never hosts, descriptions or schemas.
- **MCP:** the `doctor` tool takes `products` and `push`, and `route_pools` takes `explain`.
- **Prices:** the price table lists Claude Opus 5.6, Claude Sonnet 5.6 and Gemini Helium.

### Fixes
- **Old plan readings:** `cedr monitor limits` shows how old each reading is and marks it `stale`, or `reset` once its window has started over. Previously an old reading still got a projection, as if it were current.
- **opencode usage:** Monitor picks up new opencode usage as soon as it is written. Previously it could miss messages until opencode merged its write-ahead log into the database. A relative `OPENCODE_DB` now resolves inside opencode's data directory.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(monitor): price gemini helium at google's list rate
* feat(monitor): price claude opus 5.6 and sonnet 5.6
* fix(monitor): reread opencode when only its wal file changed
* feat(guard): report surface change counts by kind in update pushes
* feat(council): show how far each council run got in council stats
* feat(sync): stop drifted commits with a pre-commit hook
* feat(doctor): diagnose one product at a time
* feat(route): explain where each plan reading came from
* feat(monitor): watch plan limits live and notify near the limit
* fix: count only council runs and notice every plan reset
* chore(release): live limits, reading explanations and a commit hook in cedr 0.23.0
* fix(monitor): say when a plan reading is stale or past its reset
* feat(monitor): show every plan on one line for prompts and status bars
* feat(route): wait until a plan has room for the work
* feat(guard): pin agent hooks and flag ones that run downloaded code
* docs(changelog): add hook pins, route wait and the one-line limits to 0.23.0
* fix: pin hook scripts from their own folder and count council seats like a pick

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.22.1...v0.23.0
</details>

## v0.22.1 (2026-12-16)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.22.1.png" alt="cedr v0.22.1: fewer writes" width="770">

**v0.22.1** · 1 change from 1 contributor

### Highlights
**`cedr monitor` no longer rewrites its database when your logs haven't changed.** On a repeat scan of 5,000 synthetic logs, disk writes fell from 1.65 GiB to zero.

### Fixes
- **Usage collection:** Monitor skips unchanged JSONL logs and saves usage from changed files in batches. Previously, each scan wrote a separate database transaction for every log.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): skip unchanged logs and batch usage writes

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.22.0...v0.22.1
</details>

## v0.22.0 (2026-12-12)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.22.0.png" alt="cedr v0.22.0: long runs" width="770">

**v0.22.0** · 6 changes from 1 contributor

### Highlights
**Routes can ask for vendor modes such as Claude Ultracode.** A harness defines each mode in `mode_options`, the T3 target options it sets, and a candidate asks for it with `modes = ["ultracode"]`. A pick turns a mode on only where the model offers those options, as T3 Code lists them, and otherwise drops it with ` (<mode> not offered)` in the reason. Delegates, `cedr route show` candidates and council members carry `modes`, and the tag shows each as `+<mode>` after the effort. See [docs/route.md](docs/route.md), Modes.

**`persistent` joins the effort ladder.** Codex offers it on GPT-6.3 Astra to work on one request for hours. It sits above `ultrathink`, so a model without it falls to the highest effort it offers.

### Features
- **Editing:** `cedr route add <route> <target> --modes <mode>,<mode>` sets a candidate's modes, and `--modes ''` removes them.
- **Readings:** readings documents take `options`, each model's option ids; the `t3` reader fills them from T3 Code.
- **Prices:** the price table lists GPT-6.3 Astra and Muse Ember 1.1.

### Fixes
- **MCP:** the server's instructions tell agents to record a route verdict once, through `route_verdict` or their own workflow's `cedr route verdict`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(mcp): let agents record a route verdict once through their own workflow
* fix(monitor): price gpt-6.3 astra
* feat(monitor): price muse ember 1.1
* feat(route): add modes and the persistent effort for long-running work
* fix(route): give no modes to a model that lists no options
* chore(release): vendor modes and the persistent effort in cedr 0.22.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.21.0...v0.22.0
</details>

## v0.21.0 (2026-12-08)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.21.0.png" alt="cedr v0.21.0: live prices" width="770">

**v0.21.0** · 3 changes from 1 contributor

### Highlights
**Model prices update without a release.** The first command that needs a price (Monitor reports, `cedr route stats`, Compare and Bench) fetches the price table from this repository's `main` branch at most once a day and caches it in `$XDG_CACHE_HOME/cedr/prices.json`. A fetch waits at most 3 seconds and is never retried in the same command. A table that fails validation, or a failed fetch, keeps the last good cache, and the table built into the binary is the fallback, so a price never fails a command. See [docs/monitor.md](docs/monitor.md), Price table updates.

### Features
- **Doctor:** `cedr doctor` adds `monitor.prices`, naming the table in use (fetched with its `checked` date and last fetch time, or built-in) and the last fetch error. Doctor itself never fetches.
- **Opt-out:** set `CEDR_NO_PRICE_FETCH` to price with the built-in table only.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(monitor): fetch the price table at runtime
* fix(doctor): never fetch the price table while planning compare suites
* chore(release): live price table updates in cedr 0.21.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.20.1...v0.21.0
</details>

## v0.20.1 (2026-12-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.20.1.png" alt="cedr v0.20.1: member seats" width="770">

**v0.20.1** · 2 changes from 1 contributor

### Highlights
**A council member you name keeps its own seat's settings.** `cedr council plan --member <harness>/<model>` takes the `effort` and `requires` of the member's own candidate, even when an earlier seat lists that harness in its `share`. It falls back to a sharing seat only when the member has no candidate of its own.

### Fixes
- **Council members:** naming a plan that has its own seat and is also shared by another seat no longer skips a runnable member or drops its grant requirements.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(council): keep a member's own seat settings over a sharing seat
* chore(release): keep a named member's own seat settings in cedr 0.20.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.20.0...v0.20.1
</details>

## v0.20.0 (2026-12-04)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.20.0.png" alt="cedr v0.20.0: shared seats" width="770">

**v0.20.0** · 2 changes from 1 contributor

### Highlights
**A council seat can go to another plan of the same vendor.** A council member or spare may set `share = ["<harness>", ...]`, naming other plans in its harness's `account` group. The seat is filled by its own harness or one of those plans, chosen by the group's strategy and then by use, as on a route, so one plan that is out, paused, cooling or avoided no longer leaves a vacancy while another has room. The seat still asks the model once. Its reason is `council`, or `council:fallback:<plan>=<why>,...` when some plans could not take it. See [docs/council.md](docs/council.md), Shared seats.
**Upgrade step:** update every machine that reads a file using `share` before saving it; older versions refuse the file and keep their last rules.

### Features
- **Route show:** each candidate in `cedr route show` JSON gains `share` (empty when unset), and text output adds `shared with <plans>`.
- **Pools and doctor:** `cedr route pools` and `cedr doctor` count a shared plan's models as routed.
- **Sync:** sync requests send `User-Agent: cedr/<version>`, so the app can leave out keys an older version cannot read.
- **Council run:** `cedr council run` still seats only plans it can start headless; a shared plan without an adapter is skipped, so the seat falls back to one that has one.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(council): share a council seat between plans of one account group
* chore(release): shared council seats in cedr 0.20.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.19.2...v0.20.0
</details>

## v0.19.2 (2026-12-04)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.19.2.png" alt="cedr v0.19.2: claude accounts" width="770">

**v0.19.2** · 2 changes from 1 contributor

### Highlights
**One status line command can serve several Claude accounts.** `cedr route statusline` matches a non-default `CLAUDE_CONFIG_DIR` to the `config_dir` of a machine's `claude-statusline` source and records usage for that source's harness. An unmatched account still shows the status line without saving a reading. An explicit `--harness` takes precedence.

### Fixes
- **Claude usage cache:** A source without a `config_dir` can use the process's cache only when `CLAUDE_CONFIG_DIR` is unset, empty or resolves to `~/.claude`.
- **Council diversity:** Quorum warnings and spare selection use the configured `account` group as the vendor, so two accounts in one group count as the same vendor.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(route): attribute claude usage and council vendors by account
* chore(release): fix claude account attribution in cedr 0.19.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.19.1...v0.19.2
</details>

## v0.19.1 (2026-12-04)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.19.1.png" alt="cedr v0.19.1: steady rests" width="770">

**v0.19.1** · 2 changes from 1 contributor

### Highlights
**A council plan rests the accounts it avoids.** With `[accounts] cooldown` set, `cedr council plan --avoid <harness>` and MCP `council_plan` now rest that harness as a route pick does, so the next pick skips it as `cooling`. `--no-record` still sets no rest.

### Fixes
- **MCP picks:** `route_pick` sets a rest or a session binding only once the pick is valid and recorded, so a refused `judges` or `escalates` link changes no account state. A stopped pick still rests the harnesses it avoided.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(route): rest accounts a council plan avoids and settle mcp picks only once recorded
* chore(release): rest accounts a council plan avoids in cedr 0.19.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.19.0...v0.19.1
</details>

## v0.19.0 (2026-12-04)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.19.0.png" alt="cedr v0.19.0: account choice" width="770">

**v0.19.0** · 4 changes from 1 contributor

### Highlights
**Choose how Route shares work between a vendor's accounts.** Plans of one vendor that set `account` to the same group are narrowed to one before the tier is ranked, by the group's strategy under `[accounts]`: `balanced` (the default, every account competes on use as before), `fill-first` (the ready account with the highest `priority`), `round-robin` (the ready account picked least recently on this machine) or `weighted` (the fewest picks per `weight` over the last day). `[accounts.groups.<group>] strategy` sets one group's strategy. Cedr only chooses: each official client runs the work on its own account. See [docs/route.md](docs/route.md), Accounts.

**A plan that hit its limit rests, and a session stays on its account.** With `[accounts] cooldown`, a harness a pick passes in `avoid` sits out as `cooling` until its rest ends, shown in `cedr route pools`; `cedr route uncool <harness>` (MCP `route_uncool`) ends it early. With `[accounts] affinity`, picks that pass the same `--session-key` (MCP `session`) keep the account the first one chose. Rests and bindings stay on the machine and never sync.

### Features
- **Pause and exclude:** `enabled = false` on a harness skips it as `paused`, and `exclude_models` keeps families or ids off it, skipped as `excluded`. Both apply to councils too.
- **Cyber access first:** grants are checked before a group is narrowed, so neither a strategy nor a session binding sends gated work to an account without the access.
- **Shared routes:** every new key is allowed in shared routes. A file without them picks exactly as before.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(route): choose between a vendor's accounts by strategy, cooldown and affinity
* test(route): keep gated work off ungranted accounts under any strategy
* chore(release): choose between a vendor's accounts in cedr 0.19.0
* fix(route): end a rest over mcp and take turns within one second

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.18.0...v0.19.0
</details>

## v0.18.0 (2026-12-04)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.18.0.png" alt="cedr v0.18.0: every account" width="770">

**v0.18.0** · 2 changes from 1 contributor

### Highlights
**Two subscriptions of the same vendor are two plans in Monitor.** `cedr monitor limits`, `cedr status`, `monitor_limits` and push read each plan harness your machine's routes define, not one T3 Code instance per vendor. A second Claude account that T3 Code runs as its own provider instance, set up as `[harnesses.claude_work]` with `t3 = "claudeAgent_work"`, is stored, reported and projected as `claude_work`, beside `claude`. Machines with one plan per vendor, or no routes file, read what they read before. See [docs/monitor.md](docs/monitor.md), Commands.

**Each Claude account reads its own usage cache.** A `claude-statusline` readings source takes `config_dir`, the Claude Code config directory its account signs in from, and reads that account's plan usage with the same signed-in account check. A single source without one works as before. See [docs/route.md](docs/route.md), Built-in readers.
**Upgrade step:** for a second Claude account outside T3 Code, add `config_dir = "<absolute path>"` to its `[[readings]] kind = "claude-statusline"` source.

### Features
- **Monitor accounts:** a harness's `t3` id replaces its default T3 Code instance, and each other plan harness is read once per instance under its own id. Routes that cannot be loaded are a warning, and Monitor reads the defaults alone.
- **Claude config per harness:** `config_dir` must be an absolute path and, like every readings source, comes only from the machine's own `routes.toml`. A source without it reads the cache of the Claude Code config cedr runs with only when it is the only such source and no other source's directory is that one.
- **Doctor:** `route.statusline` checks each Claude plan (`claude`, every harness a `claude-statusline` source names, and every plan harness T3 Code runs as Claude), reads a source's `settings.json` from its `config_dir`, and matches a status line's `--harness` exactly.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(monitor): read every plan account the routes define
* chore(release): track each account of the same vendor as its own plan in cedr 0.18.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.17.0...v0.18.0
</details>

## v0.17.0 (2026-12-02)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.17.0.png" alt="cedr v0.17.0: security routing" width="770">

**v0.17.0** · 5 changes from 1 contributor

### Highlights
**Security work goes only to accounts a vendor approved for it.** Vendors gate cyber capability by account: Anthropic's Cyber Verification Program, OpenAI's Daybreak and Google's Fairwind. A machine now declares what its accounts hold as grants, `cyber.defense` and `cyber.offense`, under `[machine] grants` in its own `routes.toml`. A candidate with `requires` is skipped as `ungranted` on a machine without the grant. Cedr never checks a grant by sending a model a request. See [docs/route.md](docs/route.md), Grants.

**A pick can stop and ask.** A route with `requires` gates the orchestrator too: when no granted delegate is free and the orchestrator lacks the grant, `cedr route pick` prints `stop:` and exits `4` (JSON `"stop": true`) instead of keeping the work. This also applies when the route is switched off. Over MCP, `route_pick` returns a stop as a tool error with the `stop:` line, so an agent never reads its empty delegate list as keeping the work.
**Upgrade step:** scripts that treat every non-zero pick as "keep the work" should handle exit 4 as "ask the user".

**A security council.** A council route can set `focus = "security"`: the `cedr council run` brief and `cedr council skill --focus security` add a security checklist asking for an exploit scenario with every finding, and findings may carry a CWE id that SARIF and GitLab output use.

### Features
- **Grant commands:** `cedr route grants`, `cedr route grant <harness> <grant>` and `cedr route revoke <harness> <grant>` list and edit `[machine] grants` in the user file, keeping its comments. MCP adds `route_grants` and `council_skill`.
- **Access programs:** a harness's `grant_options` add target options to a granted pick, so a Codex pick carries `cyberAccessProgram` (`daybreak_blue` or `daybreak_red`), and `cedr council run` passes it as `--cyber-access-program`.
- **Refused verdict:** `cedr route verdict <id> refused` records work a vendor's safeguards declined or answered through another model. `cedr route stats` counts it, and it syncs with history.
- **Declined reviews:** a reviewer that cannot review replies `Declined: <reason>` (or JSON `"declined"`). It does not count towards the quorum and is never replaced in the same run; merge JSON lists it under `declined`.
- **CI grants:** `cedr council run --grant <harness>=<grant>` and the Action input `council-grants` grant access for one run where no user file exists.
- **Doctor:** `route.grants` lists each harness's grants and warns about routes no declared grant can serve, and about grants a provider shows no sign of.
- **Machine snapshot:** `cedr route sync` sends each harness's grants, so the app can show them.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs(route): contract for cyber grants, security councils and refused work
* docs(council): a declined review is complete and never replaced in the same run
* feat(route): route security work by each account's cyber access
* chore(release): cedr 0.17.0 routes security work by cyber access
* fix(route): return a stopped pick as an mcp tool error

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.16.1...v0.17.0
</details>

## v0.16.1 (2026-12-01)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.16.1.png" alt="cedr v0.16.1: current prices" width="770">

**v0.16.1** · 2 changes from 1 contributor

### Highlights
**Gemini 4 Carbon and Argon cost what Google now charges.** Monitor and Bench price `gemini-4-carbon` and `gemini-4-argon` at $4 per million input tokens, $20 output and $0.20 cached input, Google's list prices from 2026-12-01. The table holds one price per model, so reports price earlier usage of both models at the new rate too.

### Fixes
- **Gemini pricing:** `gemini-4-carbon` and `gemini-4-argon` move from $2, $10 and $0.10 to $4, $20 and $0.20 per million tokens; cache writes stay at the input rate.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): price gemini 4 carbon and argon at google's december list prices
* chore(release): price gemini 4 carbon and argon at google's december list prices as cedr 0.16.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.16.0...v0.16.1
</details>

## v0.16.0 (2026-11-22)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.16.0.png" alt="cedr v0.16.0: full coverage" width="770">

**v0.16.0** · 10 changes from 1 contributor

### Highlights
**Tell a quiet agent from one Monitor could only partly read.** Each `cedr monitor` report now carries coverage for every agent found on the machine: sessions with usage, sessions seen without final usage yet (Copilot sessions not shut down, Antigravity conversations still being written), malformed records, and what cannot be counted and why. Text output adds a line only for an agent whose coverage is incomplete; `--format json` adds a `coverage` object. Pushes are unchanged.

**opencode 2.x usage counts again.** Monitor reads opencode's `session_v2`, `session_message` and `session_part` tables beside the legacy message table, so newer opencode installs no longer show as unsupported. A migrated database is counted once, and subagent sessions count as subagent usage. A database an earlier version already read is read again once, and usage it already pushed moves to its corrected project.

**Doctor checks the cedr MCP server in every agent.** `cedr doctor` adds an `mcp.<client>` check for Claude Code, Codex, Grok Build, Gemini CLI, Cursor, Copilot in VS Code, OpenCode, Muse Code and Antigravity, and prints the command or config snippet that adds a missing registration. `cedr init` uses the same plan without rewriting desktop client configuration.

### Features
- **Legacy skill pins:** `cedr guard verify` reports skill pins written before typed hashes as `CV006` warnings, with the `cedr guard lock` command to refresh them. `--require-typed-pins`, the Action input `require-typed-pins: true` and the MCP `guard_verify` option `require_typed_pins` make them errors. See [docs/guard.md](docs/guard.md).
- **GitLab CI provenance pushed:** Compare now sends the GitLab job and merge request with pushed results, as it does for GitHub Actions runs.

### Fixes
- **Bench recovery:** a recovery lock is released explicitly before retrying, so a concurrent run no longer waits on a lock a forked process kept open.

### Docs
- **README:** opens with the problem cedr solves and one line per product, and the repository has a social preview image for shared links.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(bench): release recovery locks before retrying
* feat(doctor): check mcp registration across supported clients
* feat(guard): warn about legacy untyped skill pins
* feat(compare): push gitlab ci provenance with results
* feat(monitor): read opencode's session_v2 schema
* feat(monitor): report source coverage beside usage
* fix(monitor): reread opencode once and repair usage whose project changed
* chore(assets): add the repository social preview image
* docs(readme): open with the problem cedr solves and one line per product
* chore(release): see what monitor could not read and check mcp in every agent as cedr 0.16.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.15.0...v0.16.0
</details>

## v0.15.0 (2026-11-21)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.15.0.png" alt="cedr v0.15.0: first run" width="770">

**v0.15.0** · 23 changes from 1 contributor

### Highlights
**Set up cedr in one command, with no account and no config to write.** `cedr init` shows what it will do, then creates starter routes for the agents on your machine, registers `cedr mcp` with Claude, Codex and Grok, and offers the hourly Monitor timer, one confirmation at a time. `cedr route init` creates the starter routes on their own. Nothing that exists is ever replaced.

**Run a Council without an orchestrator, on your machine or in CI.** `cedr council run <route>` starts each reviewer headless and read-only in its own copy of `HEAD`, collects the reports, merges them in strict mode and prints the gate. The GitHub Action's new `council` input runs it on pull requests from the same repository and posts the findings as one pull request review, with inline comments on the changed lines.

**See your day on one screen, and what each model costs per accepted task.** `cedr status` shows each plan's closest limit, what today and the last seven days cost at API prices, picks still waiting for a verdict, and this repo's Sync and Guard state. `cedr route stats` now joins picks to Monitor sessions and reports cost per accepted task for each route and model.

**Review a changed tool description with both texts.** When an MCP server rewrites a tool's description, `cedr guard diff`, `outdated` and `remote` print the old text above the new one.

### Features
- **Starter routes:** `cedr route init [--harness H]... [--orchestrator H/MODEL] [--dry-run]` writes `review.code`, `code.impl`, `research.gather` and, with two or more vendors, `review.council`, using model families that resolve at pick time. See [Starter routes](docs/route.md#starter-routes).
- **First-run setup:** `cedr init [--yes] [--dry-run] [--format json]` asks before each step, continues past a failed one, and ends with the doctor summary. Without a terminal or `--yes` it only previews. See [docs/onboarding.md](docs/onboarding.md).
- **Council run:** `cedr council run <route> [--base REF | --diff RANGE] [--member H/M]... [--timeout SECS] [--out DIR]` supports Claude (plan mode) and Codex (read-only sandbox) today; other members are skipped and spares step in. See [Run](docs/council.md#run).
- **Council in the Action:** inputs `council`, `council-base`, `council-timeout` and `council-comment`; reviewers use the vendor API keys from the workflow's secrets, fork pull requests are skipped, and a blocked or incomplete gate fails the step. See [docs/council.md](docs/council.md).
- **One pull request comment:** the Action's `comment: true` keeps a single comment updated with Guard findings, server updates, Sync drift and the Compare table.
- **SARIF and GitLab output:** `cedr guard lint`, `cedr guard verify`, `cedr sync check`, `cedr council merge` and `cedr council run` take `--format sarif` (SARIF 2.1.0, for code scanning) and `--format gitlab` (Code Quality). `council merge` also takes `--format github`.
- **Cost per accepted task:** `cedr route verdict ... --session ID` links a pick to its Monitor session; without it, a pick matches when exactly one session of its agent and model started before its verdict. `reworked` counts as accepted for cost and is shown apart.
- **Verdicts from outcomes:** `cedr council merge --author-pick ID` records `accepted`, `reworked` or `rejected` from the gate, `cedr compare run --pick ID` records one from the comparison, and `cedr route history --unjudged` lists picks without a verdict. Existing verdicts are never replaced.
- **Guard over MCP:** `cedr mcp` adds read-only `guard_lint`, `guard_verify` and `guard_outdated`, and a `status` tool.
- **Stale pins after Sync:** `cedr sync` warns when MCP entries it wrote no longer match their Guard pins and names `cedr guard lock`; `cedr sync check` reports the same as a warning.
- **Preview a Monitor push:** `cedr monitor push --dry-run` prints the destination, the start in force, the first and last hour, rows by agent, project labels and anything missing, sending and saving nothing. MCP gets `monitor_push_plan`.
- **Council strict mode:** `--strict`, or `strict = true` on a council route, requires each text report to end with `End of review.`; a report without it does not count towards the quorum.
- **GitLab CI provenance:** Compare records the GitLab job and merge request in the saved result. It is not pushed yet: the app links GitHub Actions runs only.

### Fixes
- **Compare budget:** `compare plan` and `compare run` now say for each variant whether its spend is `enforced` (Claude stops itself at what is left), checked `between_trials` (one trial can go over) or `unpriced`. A run that ends over budget records the excess and the trial that crossed it in `overrun`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(guard): show both descriptions in review order
* docs(guard): align status with the discovery and diff contracts
* feat(guard): expose read-only checks over mcp
* feat(sync): warn when mcp changes leave guard pins stale
* feat(route): generate starter routes for installed agents
* feat(init): guide first-run setup without an account
* feat(status): summarize local usage and repository drift
* fix(route): name starter families that resolve for grok and muse
* fix(compare): state what the budget guarantees for each variant
* feat(monitor): show what a push would send with --dry-run
* feat(council): add a strict mode that refuses to pass on cut-off reports
* fix(monitor): save the push start before reading rows
* chore(release): set up cedr in one command and see the day with cedr status as cedr 0.15.0
* feat(guard): add sarif and gitlab output and gitlab ci provenance
* feat(council): emit merged findings as annotations, sarif and gitlab
* feat(action): add one sticky pull request comment
* fix(compare): push ci provenance only for github actions runs
* feat(council): run reviewers and merge their reports
* feat(action): run council and post one pull request review
* feat(route): report cost per accepted task
* feat(route): record verdicts from council and compare
* docs(readme): lead the quick start with commands that need no account
* chore(release): add council run, ci output and cost per accepted task to cedr 0.15.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.14.1...v0.15.0
</details>

## v0.14.1 (2026-11-19)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.14.1.png" alt="cedr v0.14.1: clear failures" width="770">

**v0.14.1** · 2 changes from 1 contributor

### Highlights
**Antigravity tasks end promptly when the model provider fails.** A failed Gemini model request, such as a 502 from Google's backend, used to leave the task waiting for its timeout and then blame the sign-in. Bench now ends the task about a minute after the failure, as an agent error that names the provider's HTTP status.

### Fixes
- **Provider failures:** Antigravity records a failed model request without answering the prompt. Bench watches for that error, reports the usage recorded so far and stops the run with `the agent's model provider failed (HTTP <status>)`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(bench): end antigravity tasks on provider errors instead of timing out
* chore(release): end antigravity tasks on provider errors as cedr 0.14.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.14.0...v0.14.1
</details>

## v0.14.0 (2026-11-19)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.14.0.png" alt="cedr v0.14.0: gemini bench" width="770">

**v0.14.0** · 3 changes from 1 contributor

### Highlights
**Benchmark Gemini models through Antigravity.** `cedr bench probe` and `cedr bench run` accept `--harness antigravity` with an `--effort` the model offers, such as `--model gemini-4-neon --effort high`. The run uses the same isolated container as every other agent, and each model request is priced.

**Upgrade step:** install Antigravity in T3 Code and point `GEMINI_HOME` at its signed-in profile. See [Bench setup](docs/bench.md#execution-and-credentials).

### Features
- **Antigravity in the container:** Bench builds the agent layer from T3 Code's managed Antigravity ACP release, checks its version and files, and drives it over ACP with a small launcher that serves Antigravity's file reads from the task workspace, as T3 Code does. `CEDR_ANTIGRAVITY_DIR` selects another installed release.
- **Exact egress:** the task network allows only `oauth2.googleapis.com`, `cloudcode-pa.googleapis.com` and `daily-cloudcode-pa.googleapis.com` on port 443.
- **Sign-in:** a prompt-free ACP session on the host lets Antigravity renew its own sign-in, then the token is mounted read-only. Each task home gets a fresh OAuth setting; the host's profile is never copied.
- **Effort and pricing:** efforts come from the session's model options, and a level the model does not offer is refused. Usage is read per model request (fresh input, cache read, output and thinking). A missing or inconsistent record leaves the trial unpriced instead of guessing.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(bench): run antigravity in the container so gemini models can be benchmarked
* chore(release): benchmark gemini models through antigravity as cedr 0.14.0
* fix(bench): serve antigravity's file reads as t3 code does

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.13.3...v0.14.0
</details>

## v0.13.3 (2026-11-19)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.13.3.png" alt="cedr v0.13.3: new prices" width="770">

**v0.13.3** · 2 changes from 1 contributor

### Highlights
**Monitor prices Gemini 4 Neon.** Neon starts a new family with no older row to stand in, so usage on `gemini-4-neon` was counted as unpriced. It now uses its own list price.

### Fixes
- **Price table:** `crates/cedr-monitor/prices.json` adds `gemini-4-neon` ($3 input, $15 output, $0.15 cached input), per million tokens at Google's standard API list price, with cache writes at the input rate since Gemini caches implicitly.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): price gemini 4 neon
* chore(release): price gemini 4 neon as cedr 0.13.3

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.13.2...v0.13.3
</details>

## v0.13.2 (2026-11-18)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.13.2.png" alt="cedr v0.13.2: new prices" width="770">

**v0.13.2** · 1 change from 1 contributor

### Highlights
**Monitor prices Claude Mythos 5.2 and the GPT-6.2 models.** Usage on `claude-mythos-5-2` was counted as unpriced, and `gpt-6.2-astra` was estimated at GPT-6 Astra's higher rates. Both now use their own list prices, as does `gpt-6.2-sol`.

### Fixes
- **Price table:** `crates/cedr-monitor/prices.json` adds `claude-mythos-5-2` ($8 input, $40 output, $0.20 cached input), `gpt-6.2-astra` ($8, $40, $0.40) and `gpt-6.2-sol` ($2, $10, $0.10), per million tokens at the vendors' standard API list prices.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): price claude mythos 5.2, gpt-6.2 astra and gpt-6.2 sol

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.13.1...v0.13.2
</details>

## v0.13.1 (2026-11-18)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.13.1.png" alt="cedr v0.13.1: bench cleanup" width="770">

**v0.13.1** · 1 change from 1 contributor

### Highlights
**Stop a Bench probe with Ctrl-C.** On Unix, interrupting a standalone probe now stops its active Docker work. If a run is killed, the next run or probe can reclaim its containers and network while other benchmarks continue.

### Fixes
- **Bench cleanup:** recovery uses the same Docker daemon and state directory as the interrupted run. Resources from v0.13.0 and earlier still need manual cleanup because those versions recorded no owner.
- **Windows configuration:** when `HOME` is unset, Cedr looks under `USERPROFILE` for its XDG directories, including the saved API key.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(bench): reclaim interrupted runs and resolve windows config paths

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.13.0...v0.13.1
</details>

## v0.13.0 (2026-11-15)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.13.0.png" alt="cedr v0.13.0: bench push" width="770">

**v0.13.0** · 2 changes from 1 contributor

### Highlights
**Send saved Bench measurements when you choose.** Run `cedr bench push --dry-run` to inspect the payload, then `cedr bench push --org ORG` to send unsent results to your organization. Running, reviewing and exporting a benchmark never uploads it automatically.

### Features
- **Explicit Bench uploads:** push all unsent results or selected IDs with `--org`, `--config`, `--dry-run` and text or JSON output. Measurements include task checks, reported usage, cost and environment facts. Prompts, output, patches, screenshots, grader details and review notes stay local. Receipts are scoped to the organization and recorded only after a matching successful reply. Results outside its history allowance are reported separately as not retained; explicit IDs can be resent. Measurement uploads do not need local artifact files.
- **Bounded requests:** measurement bodies are limited to 256 KiB. Uploads reuse authenticated transport, redacted failures and the bounded retry policy for a busy organization. No API key is needed for a dry run.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(bench): push saved measurements explicitly
* docs(bench): explain review before measurement uploads

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.12.1...v0.13.0
</details>

## v0.12.1 (2026-11-15)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.12.1.png" alt="cedr v0.12.1: sign-in" width="770">

**v0.12.1** · 3 changes from 1 contributor

### Highlights
**Claude flagships run again.** `cedr bench` and `cedr compare` no longer stop with `host sign-in check failed` for a signed-in Claude user whose model is Fable 5.2, or Opus 5.5 or Sonnet 5.5 on a cold cache.

### Fixes
- **Claude sign-in check:** the one-word host check before each Claude run was capped at $0.01, less than Fable 5.2 charges for that reply. The cap is now $0.25 and only bounds a runaway; the check itself is unchanged and stays outside run totals.
- **`cedr council plan` exit code:** the plan's own readiness sets the exit status, and the build no longer trips the newer Rust toolchain's unused-result lint.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(council): ignore the pick's exit code that the plan replaces
* fix(bench): let the claude sign-in check afford a flagship reply
* chore(release): fix the claude sign-in check as cedr 0.12.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.12.0...v0.12.1
</details>

## v0.12.0 (2026-11-14)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.12.0.png" alt="cedr v0.12.0: bench" width="770">

**v0.12.0** · 34 changes from 1 contributor

### Highlights
**Benchmark one configuration.** Run `cedr bench run --harness claude --model MODEL` on a frozen public suite for code checks, list cost and visual artifacts.

**Compare setups in clean agent homes.** The old Bench is now Compare; vendor trials exclude user agent setup, with platform limits below.

**Upgrade step:** follow the moves and renames in Breaking before running existing suites.

### Breaking
- **Bench becomes Compare:** no alias; switch scripts to `cedr compare` and MCP calls to `compare_plan`, `compare_history` and `compare_show`.
  **Upgrade step:** move `.cedr/bench/` to `.cedr/compare/`, saved results from `cedr/bench/` to `cedr/compare/`, and `bench-pushed-<org>.txt` to `compare-pushed-<org>.txt`. Move the old results before the first new Bench run; Bench history silently ignores them. A remaining `bench_budget_usd` key blocks Compare, even with a command-line cap. Rename it to `compare_budget_usd` and rename Action inputs `bench`, `bench-budget-usd`, `bench-fail-on`, `bench-allow-unpriced` to their `compare` equivalents. Coordinate hosted `/bench/runs` and `/bench/settings` migrations to `/compare/runs` and `/compare/settings`. New result ids start with `c-`.

### Features
- **Standard Bench:** one harness, model and effort works through a frozen edition in order. Code tasks provide a correctness gate; compare cost per solved code task and time per task, and judge the visual artifacts yourself. Run `cedr bench probe` with the same harness and model to check the context fingerprint and shell/file readiness separately. Docker pins toolchains, fonts and browser, limits agent egress to provider hosts, and keeps graders offline. Font and annotation rules belong to the suite.
- **Local results:** use `history`, `show`, `bench_history` and `bench_show` to read saved runs, then `cedr bench export ID --out DIR` to publish results and screenshots yourself. The edition's goal never stops work; `--stop-at-usd` adds an optional stop. Bench runs only in containers; the result records `eligible`.
- **Request-tier pricing:** Bench prices Claude cache writes by their reported lifetime and applies Haiku 5.5's fivefold rate above 100,000 prompt tokens per request. Monitor's aggregated counts still use base rates.

### Fixes
- **Repeatable trials:** Claude and Codex use filtered shadow homes that preserve toolchains and git configuration, plus fresh agent config directories with only linked sign-ins. User agent setup and account connectors stay out; Compare still loads the repo's setup. The custom `command` harness remains unisolated.
- **Completed Claude runs:** a terminal response ends the container invocation even when a background tool remains alive, preserving final usage for grading.
- **Probe and visual failures:** readiness explicitly names the native patch/file-write tool and accepts trailing whitespace only; missing visual submissions are graded task failures, while missing artifacts promised by a grader remain errors.

- **Verified isolation:** Docker Engine 28 or newer is required; Bench records an absent task-network gateway, or checks its reported gateway and a listening host port, and checks outside connectivity and DNS isolation after attaching the egress proxy, before inference. Containers use the invoking UID/GID, bounded memory, process counts and temporary storage. Rootless or remapped bind ownership is refused with an explanation.
- **Discovery cleanup:** model-capability discovery containers are stopped and verified absent before trials, including a bounded wait when Docker is already removing one, so an app-server cannot keep the task container name busy.
- **Sign-in handling:** cedr never writes a sign-in file. Shared tool-free Bench and Compare host checks use the real agent home so only vendor code coordinates renewals. Claude host checks have a separate $0.01 cap per check outside trial totals. Task containers mount sign-ins read-only and exclude renewal hosts; a failed task stops without retry. Compare links the real sign-in and reports when a vendor replaces the link, without copying a renewal back.
- **Cost and reference integrity:** missing billable token classes leave cost unknown, hourly cache writes use their reported rate, and `--set-reference` cannot replace an existing fingerprint or qualify a run for listing; a published reference match requires every input token class. Unknown costs display a known subtotal and cannot claim the run is within goal. Probe references live outside the frozen edition digest and can be published later. Their optional `tolerance` defaults to 16 tokens, accepts at most 64, and is recorded in probe results.
- **Auditable task results:** timeouts score zero and can complete a run; grading seeds are recorded. Workspace symlinks are skipped, agents and graders run in containers, and code and visual patches are saved for audit. Saved patches disable Git content transformations and include ignored files and nested repository contents as ordinary files. Each patch is replayed against a pristine starting tree and compared byte for byte with the grader copy; `evidence_mismatch` cannot be reviewed clean and always blocks listing. The tamper scan checks added or changed lines against the starting commit, keeping submitted line numbers and dropping ordinary entry points, imports and process exits. Signals preserve correctness scores and block listing until a person reads the saved patches and records `cedr bench review ID --clean --note TEXT` after every flagged task's retained patch hash is verified; `--tampered` keeps the run ineligible. Reviews replace earlier reviews atomically, are validated on load, and appear in `show`, export and `bench_show`. The credential masker uses the GitHub Actions runner encoder list and byte-substring matching. A match discards the task patch and submitted metadata, refuses clean review and requires a new run. Agent event streams are parsed for usage and discarded. Export writes results and screenshots, with signal kinds only; patches and tamper paths stay local.

### Verification limits
- **Gemini CLI:** the adapter is built from its documentation and has no signed-in live verification. File-based sign-in is refused until a tool-free host check is verified; supported API-key credentials remain available.
- **Antigravity:** Bench refuses this harness until container support is available; use Compare for local comparisons.
- **Platforms:** macOS and Windows are untested for the container path. Claude macOS Keychain sign-in with a non-default config directory is untested. On Windows, a trial needs permission to create symbolic links; Windows isolates the agent config directory only, so a Codex trial records `clean_home: false` and is not fully clean.
- **Grader trust:** hidden tests share the submission process. Nonces defeat early exits and printed fakes; plain equality and file hashing check task contracts, while wall-clock deadlines bound performance checks. Clean-tree replay and local patches support human review. Explicit comparison hooks, imported-module writes, builtin prototype writes and introspection prompt review, but eligibility does not prove absence of tampering; a clean review is a person's statement. A process boundary and published evidence are planned for edition 2.
- **Live checks:** complete container runs used Claude Haiku and GPT-6 Luna at low effort; both sign-ins still authenticated afterward. The narrowed audit emits no signals for either saved run's code patches or any reference solution. The revised Codex readiness prompt passed six consecutive container checks without retry; six fingerprint checks each reported 13,864 input tokens. The earlier 20-token difference cannot be attributed because its request context was not retained; references remain unset until publication. Runs use unpinned local images and cannot qualify for listing.
- **Container effort:** container effort discovery uses the installed Claude or Codex layer; other container adapters refuse explicit effort until their metadata is verified.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(compare)!: rename bench and isolate vendor trial homes
* fix(releases): preserve published banner sources
* fix(compare): preserve toolchains in clean trial homes
* docs(bench): define the standard benchmark contract
* docs(bench): separate fingerprint and tool readiness probes
* feat(bench): run standard suites with isolated coding agents
* fix(bench): build suite images and price claude request tiers
* fix(bench): finish claude trials after the terminal response
* fix(bench): trim trailing whitespace in readiness files
* fix(bench): grade missing visual submissions as task failures
* chore(release): prepare bench and compare as cedr 0.12.0
* fix(bench): harden isolation, accounting and audit results
* chore(release): document benchmark verification limits
* fix(bench): stop discovery containers before running trials
* fix(bench): explain remapped uid failures in local graders
* fix(bench): verify isolation after attaching the egress proxy
* chore(release): record final benchmark verification limits
* fix(bench): scan only submitted lines for tamper signals
* fix(bench): stabilize probes and bound fingerprint tolerance
* feat(bench): record human tamper reviews
* fix(agent): keep newer sign-ins when trials renew credentials
* fix(bench): retain full evidence and report incomplete costs
* fix(agent): preserve usable sign-ins across concurrent renewals
* fix(bench): verify graded bytes and detect grader manipulation
* fix(agent): rank every displaced sign-in before cleanup
* fix(bench): leave container host renewals to vendor clis
* fix(bench): audit module assignments without flagging calls
* fix(agent): keep displaced sign-ins on equal write times
* docs(agent): distinguish sign-in links from saved renewals
* test(agent): retain the last token when exchange retries exhaust
* fix(bench): retain concurrent sign-ins without overwrites
* refactor(bench): simplify isolation and export guarded evidence
* fix(bench): mask sign-in values in results and stop saving transcripts
* chore(release): date cedr 0.12.0 and list every change

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.11.3...v0.12.0
</details>

## v0.11.3 (2026-11-13)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.11.3.png" alt="cedr v0.11.3: muse ember" width="770">

**v0.11.3** · 2 changes from 1 contributor

### Highlights
**Muse Ember shows a cost.** Monitor and Bench price `muse-ember-1.0` at Meta's list prices instead of reporting it as unpriced.

### Fixes
- **Muse Ember pricing:** adds `muse-ember-1.0` at $0.10 per million input tokens, $0.50 output and $0.004 cached input.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(monitor): price muse ember 1.0
* chore(release): price muse ember as cedr 0.11.3

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.11.2...v0.11.3
</details>

## v0.11.2 (2026-11-12)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.11.2.png" alt="cedr v0.11.2: gemini 4 carbon" width="770">

**v0.11.2** · 2 changes from 1 contributor

### Highlights
**Gemini 4 Carbon shows a cost.** Monitor and Bench price `gemini-4-carbon` at Google's list prices instead of reporting it as unpriced.

### Fixes
- **Gemini 4 Carbon pricing:** adds `gemini-4-carbon` at $2 per million input tokens, $10 output and $0.10 cached input. Google raises Carbon and Argon to $4, $20 and $0.20 on 2026-12-01, and a later release follows.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(monitor): price gemini 4 carbon
* chore(release): price gemini 4 carbon as cedr 0.11.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.11.1...v0.11.2
</details>

## v0.11.1 (2026-11-12)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.11.1.png" alt="cedr v0.11.1: gemini 4 hydrogen" width="770">

**v0.11.1** · 3 changes from 1 contributor

### Highlights
**Gemini 4 Hydrogen shows a cost.** Monitor and Bench price `gemini-4-hydrogen` at Google's list prices instead of reporting it as unpriced. Route already picks Hydrogen from the models Antigravity lists, so routing needs no update.

### Fixes
- **Gemini 4 Hydrogen pricing:** adds `gemini-4-hydrogen` at $1.50 per million input tokens, $7.50 output and $0.075 cached input.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs(agents): point the hosted app note at the real prices.json path
* feat(monitor): price gemini 4 hydrogen
* chore(release): price gemini 4 hydrogen as cedr 0.11.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.11.0...v0.11.1
</details>

## v0.11.0 (2026-11-10)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.11.0.png" alt="cedr v0.11.0: new models" width="770">

**v0.11.0** · 3 changes from 1 contributor

### Highlights
**A new model version is priced the day it ships.** Monitor and Bench price a model with no row of its own by its family's newest older version (`claude-fable-5-3` as `claude-fable-5-2`, `gpt-6.2-sol` as `gpt-6.1-sol`), so a point release no longer waits for a cedr release to show a cost. A row now matches only its own version, so `claude-opus-5-6` takes `claude-opus-5-5`'s price, not `claude-opus-5`'s.

**Estimates are named.** `cedr monitor --format json` adds `familyPriced`, mapping each model priced this way to the row it was priced by, and the text report lists them as estimates. `cedr bench plan` warns when a `codex` variant's price is one. Models such as `claude-sonnet-4-5` and `claude-opus-4-6`, which the table covered through a shorter row, keep the same price and now appear under `familyPriced`.

### Features
- **Fable 5.2 pricing:** adds `claude-fable-5-2` at Anthropic's list prices.

### Fixes
- **Sync tests:** pass when `localhost` resolves to IPv6 first.

<details>
<summary>Full changelog</summary>

#### What's Changed
* test(sync): stop sync tests failing when localhost resolves to ipv6
* feat(monitor): price new model versions by their family
* chore(release): prepare model family pricing as cedr 0.11.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.10.0...v0.11.0
</details>

## v0.10.0 (2026-11-06)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.10.0.png" alt="cedr v0.10.0: polish" width="770">

**v0.10.0** · 28 changes from 1 contributor

### Highlights
**Start locally without an account.** `cedr doctor` skips the optional API key when no organization is configured and skips Monitor sources absent from the machine and push scheduling without an organization. Route parse errors include the loader's path and reason. Missing model lists and misspelled efforts now get actionable Route diagnostics, and the README's Route quick start includes Claude's model list.

**Keep shared instructions and hand edits under control.** Sync accepts direct `CLAUDE.md` and `GEMINI.md` links to the repo's `AGENTS.md`, preserves file permissions, and says which source needs a hand edit and what `--force` discards.

**Review reports must contain a review.** Council refuses empty and failed text replies, accepts common Markdown formatting, and reports malformed findings instead of silently losing them. Its MCP tool now publishes the report objects clients should send.

### Breaking
- **Text review completion:** a text report without findings must include a valid `Score: <n>/10` or `No findings.` line. Empty, failed and malformed finding reports return exit 2. JSON reports with `"findings": []` remain valid.
  **Upgrade step:** have reviewers use the format from `cedr council skill`, or submit JSON reports. Fix any finding line the merge names before retrying.
- **Doctor's optional account:** without an organization configured, a missing API key is `skip` and no longer makes the command exit 1. Invalid keys still fail, as do missing keys when hosted features require one.
  **Upgrade step:** account-health scripts should inspect `key.present` and `key.valid` in `--format json` instead of using Doctor's exit code as proof of an account.

### Fixes
- **Council:** refuses numbered reviews past the route's last allowed review, distinguishes reviews from revisions in text output, and preserves findings for filenames containing spaces and delimiters, handles mixed separators, lowercase severity and line-column locations, normalizes list markers, headings, blockquotes and bold labels, and ignores commentary in the documented earlier-fix form.
- **Sync:** imports Claude's `Bash(git:*)` and `Bash(rm:*)` as command prefixes for every supported target; existing generated instruction files can become shared links without stale lock ownership blocking the change. New Unix files follow the umask; replaced files keep their permissions.
- **Monitor:** counts and costs sessions by harness and session id together, keeping separate sessions separate without changing stored data or push shapes.
- **Guard:** rejects non-object JSON MCP configuration roots before writing a lock. Clean text lint output names the number of instruction files, skills and servers checked; JSON and GitHub output keep their shapes.
- **CLI guidance:** hides the legacy top-level `remote` command while keeping it working, aligns help examples and Route statistics, groups Doctor checks by product, and explains the steps after `cedr bench init`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(council): stop merges past the last review and say rounds counts revisions
* chore(release): ship the council last review cap as cedr 0.9.4
* fix(council): reject text reports that never finished or drop findings
* fix(mcp): publish council_merge reports as report objects
* fix(doctor): warn on harnesses with no model list and skip an unneeded key
* fix(cli): hide the legacy remote command and align help examples
* fix(route): give every route stats column a fixed width
* fix(sync): say where hand edits belong when refusing a file
* fix(sync): keep a CLAUDE.md or GEMINI.md link to AGENTS.md
* fix(sync): import Claude's Bash(git:*) permissions as shell:git
* fix(monitor): count and cost sessions by harness and id
* fix(guard): reject JSON agent configs that are not objects
* fix(cli): say what comes next after bench init and a clean guard lint
* feat(doctor): warn on route efforts off the ladder that no model offers
* style: satisfy clippy in the doctor key check and sync link test
* fix(doctor): trust the codex reader's model list in route.targets
* fix(cli): preserve review findings and reduce setup friction
* fix(council): locate finding fields by severity and reject lost formats
* fix(cli): normalize review containers and scope effort diagnostics
* chore(release): prepare cli feature polish as cedr 0.10.0
* fix(council): reject decorated severity prefixes before merging
* fix(cli): reject incomplete findings and explain route setup errors
* fix(council): group findings when only the filename is marked up
* fix(council): reject labelled severity findings and normalize underscores
* fix(council): preserve literal filename characters in marked locations
* fix(council): distinguish verification prose from finding labels
* fix(cli): preserve claim text and avoid redundant setup work
* fix(cli): retain explicit review findings and skip optional setup

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.9.3...v0.10.0
</details>

## v0.9.4 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.9.4.png" alt="cedr v0.9.4: last review" width="770">

**v0.9.4** · 2 changes from 1 contributor

**Release status:** included in v0.10.0 without a separate release.

### Highlights
**A council stops at its last review.** A route's `rounds` counts revisions, so `rounds = 3` allows four reviews. Once the last one blocks, the gate stands: `cedr council merge` and the `council_merge` MCP tool now refuse a later `--round` (exit 2) and record nothing, so a run can no longer pass after its gate stood.

### Fixes
- **Council merge:** a numbered `--round` past `rounds + 1` is a usage error naming the last review. Unlimited rounds are unchanged.
- **Council text:** `next: revise (revision N of M)` and the brief title `(revision N of M)` count revisions; `cedr route history` prints council records as `review <round> of <rounds + 1>`, so the last review reads `review 4 of 4`, not `round 4/3`. JSON is unchanged.
- **Council stats:** text labels the run counts `revised_runs` and `passed_after_revision_runs`; they count runs, not revisions, as the JSON fields `revised` and `passed_after_revision` always have.
- **Council skill:** the score table in `cedr council skill` counts reviews (`Reviews: 2`, `Review 1`).

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(council): stop merges past the last review and say rounds counts revisions
* chore(release): ship the council last review cap as cedr 0.9.4

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.9.3...1b97b715c60031f1606a41a787b091d4151d086b
</details>

## v0.9.3 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.9.3.png" alt="cedr v0.9.3: shadows" width="770">

**v0.9.3** · 2 changes from 1 contributor

### Highlights
**`sync.shadowed` checks the shared skills folder in every repo.** Sync writes every skill into `.agents/skills/` whatever `targets` names, so `cedr doctor` now reports a skill there that Codex, Antigravity, Cursor or opencode also loads from elsewhere, even when `targets` names only another agent.

### Fixes
- **Doctor:** `sync.shadowed` counts the shared `.agents/skills/` folder for the agents that read it in every repo with Sync skills, and still checks Claude's and Grok's own folders only when `targets` names them.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(doctor): count shared skills sync writes whatever its targets
* chore(release): ship shared skill shadow checks as cedr 0.9.3

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.9.2...v0.9.3
</details>

## v0.9.2 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.9.2.png" alt="cedr v0.9.2: t3 aware" width="770">

**v0.9.2** · 2 changes from 1 contributor

### Highlights
**Picks ask each model only for an effort it offers.** When T3 Code (or any readings source) lists a model's effort option, an effort the model lacks becomes the nearest it offers (Grok's `max` becomes `xhigh`), the reason says so, and a harness whose routes name no effort option still gets its effort through T3 Code.

**T3 Code decides which plans can take work.** On a machine that reads T3 Code, a provider disabled or signed out there counts as absent, and one T3 Code reports installed counts as present, even with nothing on `PATH`.

**Doctor finds routes and skills that went astray.** `route.targets` names route targets no offered model matches, and `sync.shadowed` names Sync skills that an agent also loads from its user folder under the same name.

This patch adds readings fields (`efforts`, `plans`), a machine snapshot field and two doctor checks, which `docs/versioning.md` would make a minor; the maintainers chose to ship them in 0.9.2.

### Features
- **Model options:** readings may carry `efforts` (each model's effort option id and values) and `plans` (the subscription a harness is signed in with); the `t3` reader fills both from T3 Code. A delegate's effort, tag and T3 target use the effort the model offers.
- **T3 Code's view:** with a `t3` readings source, T3 Code's provider cache, when checked within the hour, makes a disabled or signed-out plan absent and an installed one present.
- **Machine snapshot:** `cedr route sync` sends `plans`, so the app can show which subscription each machine's plans use.
- **Doctor:** new `route.targets` and `sync.shadowed` checks.

### Fixes
- **Antigravity pools:** model families are capped after they are deduplicated, so many versions of one family cannot crowd out another.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(route): use t3 code's model options, provider health and skill lists
* chore(release): ship t3 code model options as cedr 0.9.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.9.1...v0.9.2
</details>

## v0.9.1 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.9.1.png" alt="cedr v0.9.1: t3 first" width="770">

**v0.9.1** · 5 changes from 1 contributor

### Highlights
**Under T3 Code, plan usage comes from T3 Code first.** A new `t3` readings source reads what T3 Code last read of every plan it runs, Antigravity included, from its own provider caches, running nothing and reading no credentials. Each plan it has no current reading for falls through to the next source, so the vendor readers stay as fallbacks. `cedr monitor limits` reads it first too, so Antigravity's limits now appear there.

**Upgrade step:** on a machine running T3 Code, add `[[readings]]` with `kind = "t3"` as the first readings source in `~/.config/cedr/routes.toml`, or rerun "Set up this machine" in the app. `cedr doctor` (`route.readers`) warns while it is missing.

This patch adds a config value (`kind = "t3"`), which `docs/versioning.md` would make a minor; the maintainers chose to ship it in 0.9.1. An older cedr refuses a routes file that uses it.

### Features
- **T3 Code readings:** `kind = "t3"` reads `$T3CODE_HOME/caches/<instance>.json` for each plan harness (its `t3` id), taking usage windows, reset times and the offered models. Claude's model windows, Antigravity's Argon pool and its pools for other vendors' models are scoped to their families; Grok's window keeps the `grok` reader's id. A reading older than `fresh_seconds` is skipped, so the next source supplies it.
- **Doctor:** `route.readers` warns when T3 Code runs on the machine and no source reads it, and `route.statusline` is ok when T3 Code supplies Claude's reading.

### Fixes
- **Stale readers:** `cedr doctor` lists only the stale readers a pick warns about, never a harness missing from the machine or one a feed already covers.
- **Family-named orchestrator:** an orchestrator or manual pick named by family (`opus`) with no model list takes the limits scoped to its versions (`opus-4-5`).
- **Monitor schedule:** a timer installed after boot now runs two minutes after install on Linux and Windows, and at load on macOS, instead of waiting for a reboot.
- **opencode:** a database in opencode's newer schema is reported as `unsupported`, naming the schema, instead of an error.
- **Monitor limits:** a run-out time at or after the window's reset is shown as none, and text output rounds the elapsed share to a whole percent.
- **Antigravity:** interrupted generations no longer count as malformed, so `monitor.sources` warns only on records Cedr cannot decode.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): start schedules on install and stop counting normal use as errors
* fix(doctor): list only the stale readers a pick warns about
* fix(route): apply version-scoped limits to a model named by family
* feat(route): read plan usage from T3 Code first
* chore(release): ship t3 code readings as cedr 0.9.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.9.0...v0.9.1
</details>

## v0.9.0 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.9.0.png" alt="cedr v0.9.0: readings" width="770">

**v0.9.0** · 8 changes from 1 contributor

### Highlights
**Route sees your Claude plan when Claude Code runs headless.** The `claude-statusline` reader also reads the plan usage Claude Code keeps for itself, so orchestrators that run Claude Code through its SDK, T3 Code among them, get Claude readings with no status line. Only that usage cache is read, never credentials, and nothing leaves your machine. `cedr doctor` says why Claude has no reading when it still has none.

**Model limits only limit their own models.** A weekly limit that applies to one model family, such as Fable's, is labelled by its family in pools and route tags (`claude s39% w45% fable2%`) and no longer counts against every other model.

**Your orchestrator shows in every tag again.** A `[orchestrator]` in your own `routes.toml` now applies over your organization's shared routes, so tags keep the delegating plan's use.

**Upgrade step:** if your routes come from your organization and tags show no orchestrator, add `[orchestrator]` with `harness` and `model` (for example `harness = "claude"`, `model = "opus"`) to `~/.config/cedr/routes.toml`. Run `cedr doctor` and check `route.orchestrator`.

### Features
- **Claude usage cache:** `claude-statusline` takes the newer of the status line capture and Claude Code's own usage cache, and keeps the model windows only the cache has. `cedr monitor limits` stores the cache too.
- **Model windows:** a readings window may name its family with `model` and its own read time with `fetchedAt`. A family ending in a version matches only that version (`opus-4-5:7%`).
- **Machine orchestrator:** a machine's `[orchestrator]` applies over shared routes, and over a repository routes file that sets none. The new `route.orchestrator` doctor check warns when no orchestrator is set.
- **T3 Code agents:** a harness whose program is not on `PATH` is present when T3 Code runs it from a provider profile, Antigravity among them. `docs/route.md` describes the readings an Antigravity source should report.

### Fixes
- **Quiet readers:** a built-in reader no longer runs or warns for a plan an earlier readings source already read.
- **Pools:** `cedr route pools` and the sync snapshot list a row for every model window family a route can pick, including versions an evaluation holds back.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(route): count agents that t3 code runs as present on the machine
* fix(route): read claude plan usage without a status line
* fix(route): keep claude model windows scoped and listed
* fix(route): age carried claude windows and match scoped families by id
* fix(route): age carried claude windows per window and warn when they are lost
* fix(route): match versioned families exactly and keep source-scoped feeds shared
* fix(route): list pool rows for model versions an evaluation holds
* chore(release): ship route readings as cedr 0.9.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.8.4...v0.9.0
</details>

## v0.8.4 (2026-11-05)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.8.4.png" alt="cedr v0.8.4: boundaries" width="770">

**v0.8.4** · 5 changes from 1 contributor

### Highlights
**Machine settings stay under your control.** Repository routes can override routing, while executable readings, sync destinations and machine identity come from your user configuration or a file you explicitly trust. Guard and Sync also validate repository inputs before using them.

**Upgrade step:** move repository `[[readings]]`, `[sync]` and `[machine]` sections into `~/.config/cedr/routes.toml`. Run `cedr doctor` to find ignored settings. Only use `--config` or `CEDR_ROUTES` for files you trust to execute commands and receive your API key.

### Breaking
- **Repository config:** automatically discovered machine sections are ignored with a warning. Absolute harness command paths are refused in repository routes.
- **Symlink pins:** skills containing symlinks report CV001 until re-locked with `cedr guard lock`. Regular-file pins remain valid. This also affects Actions downloading the latest CLI; pin a release when coordinating an upgrade.
- **Redacted locks:** newly written Guard locks omit URL user info, queries and fragments. Older clients may report CV004 on these locks. Re-lock old files and rotate any credentials that reached Git history. URL paths remain visible; keep secrets in headers or environment variables.
- **Sync ownership:** invalid lock versions, paths, targets or owned keys are refused, even with `--force`. Remove invalid entries or regenerate the lock. A lock entry cannot silently authorize replacing handwritten instructions.
- **Skill frontmatter:** YAML nesting, including alias expansion, is limited to 128 levels. Recursive aliases are refused with a lint finding.

### Fixes
- **Guard:** distinguish files from symlinks, validate live remote configuration against its pinned launch, and invalidate cached remote results when that configuration changes.
- **Route:** sanitize failed readings requests and run built-in account probes outside the current checkout. Doctor reports ignored repository machine settings.
- **Sync:** validate ownership before writing or deleting files, while preserving unrelated merged settings and legitimate stale outputs.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs(agents): spell out the release notes format and check it in a test
* docs(changelog): restore the release hero style and redo the 0.8.x notes
* fix: enforce repository input boundaries
* chore(release): prepare cedr 0.9.0
* chore(release): ship security fixes as cedr 0.8.4

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.8.3...v0.8.4
</details>

## v0.8.3 (2026-11-03)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.8.3.png" alt="cedr v0.8.3: council, your way" width="770">

**v0.8.3** · 6 changes from 1 contributor

### Highlights
**Keep members on standby.** Mark a council member `spare = true` and it uses none of its plan until another member can't take a review. Your smallest plan can back up the others without being spent on every change.

**Give each plan its own limits.** A route can now use nearly all of Codex and stop much earlier on Muse, without changing how those plans behave anywhere else.

**Let a review run until it's done.** `rounds = "unlimited"` keeps reviewing while the change improves, and stops by itself when the same blocking findings come back, so it can't loop.

**Your agent knows the procedure.** `cedr council skill` prints the whole review, including how to start members in T3 Code. Agents get settings for who fixes findings, and members can score the change.

**Upgrade step:** upgrade every machine that shares a `routes.toml` before using `harness_thresholds`, `spare`, `fixes`, `advisory`, `spares` or `rounds = "unlimited"`, because older versions refuse the file. Nothing changes for a file that doesn't use them.

### Features
- **Spares:** `spare = true` keeps a member out of a review unless a member can't take it because it is out of plan room, easing off and unable to take this size of work, not installed, or failed partway. `spares = "all"` fills every empty seat and `spares = "quorum"` only as many as the quorum needs. The plan names each stand-in with `spare_for`, and merges record who stood in for whom.
- **Limits per plan:** `[routes."review.council".harness_thresholds.codex]` takes any `thresholds` key and beats the route's own limits for that plan. `cedr route thresholds --route R --harness H` shows and edits them.
- **Unlimited rounds:** pass the last merge's JSON with `--previous`. When every blocking finding returns within 10 lines of where it was, the merge stops with `stalled: true`. This works on numbered rounds too, whenever `--previous` is given.
- **Who acts on findings:** `fixes` says whether the agent fixes blocking findings or asks you, and `advisory` whether it applies, lists or asks about the rest. The plan returns both, so every agent follows them.
- **Named members:** `cedr council plan --member codex/sol` plans exactly the members you name. One that is unavailable is reported, not replaced.
- **Scores:** a report may carry a score out of 10, as `"score": 8` or a `Score: 8/10` line. Merges show scores beside the gate, and they sync to the app as numbers only. A score never decides the gate.
- **Vendor warning:** the plan warns when one vendor alone could reach the quorum, because different vendors miss different things.

### Changes
- Revision briefs now tell the author to fix only what the change needs, and to list anything else as a follow-up.
- Docs and Sync notes say Claude, Gemini, Muse and Grok. Harness ids, targets, paths and JSON are unchanged.

Contracts: [docs/council.md](https://github.com/Sheernox/cedr/blob/v0.8.3/docs/council.md) and [docs/route.md](https://github.com/Sheernox/cedr/blob/v0.8.3/docs/route.md).

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(route): let a route give one plan its own limits ([#26](https://github.com/Sheernox/cedr/pull/26))
* docs: call agents Claude, Gemini, Muse and Grok everywhere people read ([#26](https://github.com/Sheernox/cedr/pull/26))
* feat(council): let members score a change and keep revisions in scope ([#26](https://github.com/Sheernox/cedr/pull/26))
* feat(council): add spares, unlimited rounds with a stall stop and agent settings ([#26](https://github.com/Sheernox/cedr/pull/26))
* build(banner): render the v0.8.3 release hero ([#26](https://github.com/Sheernox/cedr/pull/26))
* chore(release): cedr 0.8.3 ([#26](https://github.com/Sheernox/cedr/pull/26))

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.8.2...v0.8.3
</details>

## v0.8.2 (2026-11-02)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.8.2.png" alt="cedr v0.8.2: bench, shared" width="770">

**v0.8.2** · 5 changes from 1 contributor

### Highlights
**Bench results now reach your team.** `cedr bench push` sends saved results to your cedr.dev organization, so everyone reads what each change did in one place. Each result carries its repo name and, on GitHub Actions, its pull request and run.

**Upgrade step:** a machine with `[sync]` set now sends each Bench run when it finishes, unless `auto = false`. To stop it, pass `--no-push` on a run, or set `[sync] auto = false`, which also stops Route's automatic sync. Prompts, agent output and paths are never sent. See [what is sent](https://github.com/Sheernox/cedr/blob/v0.8.2/docs/bench.md).

### Features
- **Pushing:** with no ids, `cedr bench push` sends unsent results saved from the current repo, matched on the repo's name and root commit. Results from other repos stay put unless you name them or pass `--all`, and sending a result twice changes nothing.
- **Automatic sends:** a finished run sends itself under the same rule as Route's automatic sync. A failed send warns and never changes the run's report or exit code, and a busy app is retried.
- **Run details:** runs record the repo name and, on GitHub Actions, the pull request number and run URL. `--repo` sets the name.
- **GitHub Action:** sends results when `push-org` and `CEDR_API_KEY` are set. A failed send only warns, and the Bench gate is unchanged.
- **Doctor:** says whether results are sent automatically, and to which organization.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(bench): send results to an organization so a team reads them together
* fix(bench): keep a bare push to the current repo and send no local paths
* fix(bench): match a bare push on the repo's history, and retry a busy app
* build(banner): render the v0.8.2 release hero
* chore(release): cedr 0.8.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.8.1...v0.8.2
</details>

## v0.8.1 (2026-11-01)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.8.1.png" alt="cedr v0.8.1: council, tuned" width="770">

**v0.8.1** · 4 changes from 1 contributor

### Highlights
**Tune a council as finely as any route.** A member can review only the work sizes you choose, so a large change can get more reviewers than a small one. `cedr route sync` also names the machine it pushes from, so the cedr.dev app can show council results per machine.

**Upgrade step:** upgrade every machine that shares a `routes.toml` before setting `sizes` on a council member, because older versions refuse the file.

### Features
- **Work sizes:** council members accept `sizes`, the work sizes each one reviews. Every size must keep at least the quorum of members; validation fails otherwise, since that work could never pass.
- **Machine names:** sync sends this machine's id with each history batch, as `machine` beside `org`. It is left out if the id cannot be read or made, and the records still sync.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(council): let members review chosen work sizes
* feat(route): name the machine when pushing history
* build(banner): render the v0.8.1 release hero
* chore(release): cedr 0.8.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.8.0...v0.8.1
</details>

## v0.8.0 (2026-11-01)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.8.0.png" alt="cedr v0.8.0: bench" width="770">

**v0.8.0** · 27 changes from 1 contributor

### Highlights
**Bench is here.** It tells you whether a change to your rules, a skill or a model helps before you merge it: real tasks against a baseline and a candidate, your tests deciding each trial, and a budget on every run that defaults to $2.00. Start with `cedr bench init`.

**Route puts you in charge.** Set plan limits per plan and per route, send different work sizes to different models, and change all of it from the command line. Route and Council can also read Grok's plan usage and balance work onto it.

**Guard watches remote MCP servers.** A remote server has no version, so a pin could never notice its tools changing. `cedr guard remote` compares what a server lists now with what you locked.

**Upgrade step:** none; cedr updates itself. Upgrade every machine that shares a `routes.toml` before using Route's new keys in it, because older versions refuse them. A lock made with `--remote` needs this version or later to diff its surfaces.

### Features
- **Bench:** `cedr bench init`, `plan`, `run`, `history`, `show` and `budget`. It runs the unmodified `claude` and `codex` CLIs, and any other agent through a `command` harness, each trial in a fresh clone. Results record the models, CLI versions, commits and a digest of the agent files, and report pass rates with 95% intervals rather than a verdict. Set the cap with `--budget-usd`, `cedr bench budget` or the app's Settings page. Ctrl-C stops the agent and keeps what the run measured. Bench needs the repo's full history, so set `fetch-depth: 0` in CI, and a suite is code, so run ones you trust. Doctor checks it, MCP gains `bench_plan`, `bench_history` and `bench_show`, and the GitHub Action gains `bench`, `bench-budget-usd`, `bench-fail-on` and `bench-allow-unpriced`. Contract: [docs/bench.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/bench.md).
- **Remote servers:** `cedr guard lock --remote` and `cedr guard remote` report added and removed tools, schema and description changes, new hosts and expanded capabilities. They send no credentials and contact only public HTTPS addresses. A server that is down or needs a login reports as that, never as unchanged. `[remote] interval_minutes` limits how often a scheduled run really reads a server. Contract: [docs/design.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/design.md).
- **Limits and models:** `[thresholds]` can be set per plan and per route, session and weekly limits can differ (`session_out`, `weekly_out`), and `conserve_sizes` and `unknown_sizes` choose what work a low or unread plan still takes. A candidate's `sizes` sends small and large work to different models. `cedr route thresholds`, `add`, `remove`, `enable` and `disable` make these changes for you and keep your file's comments. `cedr route show` explains what a route would pick at each size and why, and `cedr route models` lists what you can choose from. Contract: [docs/route.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/route.md#thresholds).
- **Grok's plan:** a built-in `grok` reader reads Grok's weekly allowance, which Council's picks use too. `cedr monitor limits` shows the reading, `cedr doctor` checks Grok's MCP registration, and `cedr route import` sets its effort option. The allowance is shared with the vendor's other products, so the percent can rise with no Grok turn. Contract: [docs/route.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/route.md).
- **Monitor:** each pushed row adds `responseSet`, a digest of the responses behind it, so a log copied between your machines counts once in the app. Past hours count once after `cedr monitor push --full` on each machine. The responses' identities never leave the machine. Contract: [docs/monitor.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/monitor.md).
- **Versioning:** what counts as public API, what each bump means, and how breaking changes reach you are now written down in [docs/versioning.md](https://github.com/Sheernox/cedr/blob/v0.8.0/docs/versioning.md).

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs(agents): record an approval only when a maintainer gave it for that exact head
* docs: drop the 0.5.0 caveat from the self-update note
* docs: stop naming specific versions in examples so they cannot go stale
* docs(guard): drop the symlink gap that guard already handles ([#16](https://github.com/Sheernox/cedr/pull/16))
* feat(route): read grok build plan usage so picks can balance it ([#16](https://github.com/Sheernox/cedr/pull/16))
* feat(monitor): identify the responses behind each pushed row ([#17](https://github.com/Sheernox/cedr/pull/17))
* feat(guard): detect tool changes on remote mcp servers ([#18](https://github.com/Sheernox/cedr/pull/18))
* fix(guard): report servers that drop tools and keep overlapping reads apart ([#19](https://github.com/Sheernox/cedr/pull/19))
* fix(guard): fail when a remote read cannot be recorded ([#20](https://github.com/Sheernox/cedr/pull/20))
* test(guard): skip the unwritable directory case when running as root ([#21](https://github.com/Sheernox/cedr/pull/21))
* build(banner): render the v0.8.0 release hero
* docs: changelog for 0.8.0
* chore(release): cedr 0.8.0
* docs(agents): let agents choose changelog section order
* docs: define the version scheme and what it promises
* feat(bench): measure whether an agent change helps with task suites
* docs: lead the 0.8.0 changelog and hero with bench
* fix(bench): stop a run whose spend the budget cannot see
* feat(route): let users set thresholds and models per plan, route and size
* fix(bench): refuse to run when the saved budget cannot be read
* fix(bench): stop the agent on ctrl-c and keep saved runs readable
* fix(route): keep each comment on its own line when editing routes.toml
* docs: finish the 0.8.0 changelog after the release review
* fix(route): keep comments through awkward candidate lists and windows line endings
* fix(bench): report an interrupt as the stop reason and save the run if output is gone
* fix(route): name the routes file as given when reporting an edit
* docs: say how a copied log counts once in the 0.8.0 changelog

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.7.0...v0.8.0
</details>

## v0.7.0 (2026-11-01)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.7.0.png" alt="cedr v0.7.0: grok" width="770">

**v0.7.0** · 14 changes from 1 contributor

### Highlights
cedr now works with Grok Build. Sync writes its files, Guard pins its skills and MCP servers, and Monitor counts its usage without opening a conversation. Route and Council don't cover it yet. cedr is also now developed in public in this repo, with issues and pull requests here. **Upgrade step:** none; cedr updates itself. A lock file that holds a Grok Build entry needs this version or later to read it.

### Features
- **Sync** has an opt-in `grok` target that writes and imports `.grok/` files: MCP servers and permission rules in `.grok/config.toml`, plus rules, skills and hooks. Grok Build holds a repo's files back until the folder is trusted, and `cedr sync` says so. Contract: [docs/sync.md](https://github.com/Sheernox/cedr/blob/v0.7.0/docs/sync.md).
- **Guard** discovers `.grok/config.toml` and `.grok/skills/`, so `cedr guard lint`, `lock` and `verify` cover them. Contract: [docs/design.md](https://github.com/Sheernox/cedr/blob/v0.7.0/docs/design.md).
- **Monitor** has a `grok` source that reads only each session's `usage.json` and `events.jsonl`, never its conversation files. It counts a forked session's copied turns once, and a subagent's usage once inside its parent. Contract: [docs/monitor.md](https://github.com/Sheernox/cedr/blob/v0.7.0/docs/monitor.md).
- **Development** moved here: read [CONTRIBUTING.md](https://github.com/Sheernox/cedr/blob/v0.7.0/CONTRIBUTING.md) to report a bug or propose a change.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs: show the v0.6.0 hero smaller in its release notes
* docs(readme): show all five products in one table so sync and monitor are found
* docs: show the v0.6.0 version in the beta chip's ring, larger
* fix(readme): stack product tiles over names so names stay inside their cells
* ci: pin every action to a commit so a moved tag cannot reach a release
* docs: make this repo the home of cedr development ([#2](https://github.com/Sheernox/cedr/pull/2))
* docs(readme): say that ideas start as issues and focused fixes can be pull requests ([#3](https://github.com/Sheernox/cedr/pull/3))
* feat: add grok build to sync, guard and monitor ([#10](https://github.com/Sheernox/cedr/pull/10))
* fix(monitor): correct grok usage and tool models collected before a session is complete ([#11](https://github.com/Sheernox/cedr/pull/11))
* fix(monitor): replace the app's copy of grok tool rows when their model or subagent mark changes ([#11](https://github.com/Sheernox/cedr/pull/11))
* docs(agents): prepare release pull requests without being asked ([#12](https://github.com/Sheernox/cedr/pull/12))
* build(banner): render the v0.7.0 release hero
* docs: changelog for 0.7.0
* chore(release): cedr 0.7.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.6.0...v0.7.0
</details>

## v0.6.0 (2026-11-01)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.6.0.png" alt="cedr v0.6.0: cedr guard" width="770">

**v0.6.0** · 5 changes from 1 contributor

### Highlights
Guard now has its own command, like every other cedr product: `cedr guard lint`, `lock`, `verify`, `outdated` and `push`. **Upgrade step:** none. cedr updates itself, and the old names such as `cedr lint` still run with the same flags, output and exit codes, so existing CI and scripts keep working.

### Features
- **`cedr guard`** holds all of Guard's commands: `lint`, `lock`, `verify`, `outdated`, `push`, `surface`, `latest` and `diff`. Help and shell completions now list only the new form. Usage events record the name you typed, and `cedr guard outdated` annotations carry the new title. Contract: [docs/design.md](https://github.com/Sheernox/cedr/blob/main/docs/design.md).
- **The GitHub Action** calls the old names on purpose, so a `version` pinned to an earlier release keeps working.

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(guard)!: move guard's commands under cedr guard like every other product
* build(banner): render release heroes smaller
* build(banner): render the v0.6.0 release hero
* docs: changelog for 0.6.0
* chore(release): cedr 0.6.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.5.2...v0.6.0
</details>

## v0.5.2 (2026-10-31)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.5.2.png" alt="cedr v0.5.2: nothing skipped" width="770">

**v0.5.2** · 4 changes from 1 contributor

### Highlights
Monitor now counts Antigravity conversations that an interrupted turn cut off. Before, such a conversation looked as if it were still being written, so it was skipped on every run and `cedr monitor sources` kept reporting Antigravity as an error. **Upgrade step:** none; cedr updates itself.

### Fixes
- An Antigravity conversation with more generations than finished steps is treated as being written only if it changed in the last 10 minutes. Once it has settled, its finished generations are counted, and the unfinished ones show as malformed in `cedr monitor sources`. Contract: [docs/monitor.md](https://github.com/Sheernox/cedr/blob/main/docs/monitor.md).

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): read interrupted antigravity conversations instead of skipping them
* build(banner): render the v0.5.2 release hero
* docs: changelog for 0.5.2
* chore(release): cedr 0.5.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.5.1...v0.5.2
</details>

## v0.5.1 (2026-10-31)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.5.1.png" alt="cedr v0.5.1: counted right" width="770">

**v0.5.1** · 4 changes from 1 contributor

### Highlights
Monitor counts Codex usage under the thread that produced it, and repairs what it already sent. A Codex rollout can carry responses from another thread (a subagent's or a forked thread's), and until now they all counted as one session. After updating, the first `cedr monitor` run rereads your Codex logs once, and the next `cedr monitor push` resends the affected hours so your organization's totals are not counted twice. Monitor also finds Antigravity conversations that T3 Code runs, and `cedr monitor push --start now` lets a machine send only usage from now on. **Upgrade step:** none; 0.5.0 updates itself.

### Fixes
- Codex responses with a `thread_id` count under that thread's session, not the rollout's ([Sheernox/cedr#1](https://github.com/Sheernox/cedr/issues/1)). Token totals were already right; session counts now are too.
- Hours already pushed under the old sessions are resent once per organization, with an empty row for each old session left without usage, so the app replaces them rather than adding to them.

### Features
- **Antigravity in T3 Code**: conversations under `~/.t3/userdata/providers/antigravity/` are read alongside `~/.gemini/antigravity*/`; a conversation found in both counts once. Contract: [docs/monitor.md](https://github.com/Sheernox/cedr/blob/main/docs/monitor.md).
- **`cedr monitor push --start all|now|<date>`** chooses where your organization's usage begins. It is saved per organization before anything is sent, and every later push (scheduled, automatic or `--full`) keeps to it. Moving it earlier sends the older usage once; moving it later stops sending older usage from the next whole hour but never removes what the app has. Without a choice, the first push sends your history as before and says so. Setup: [cedr.dev/docs/monitor/setup](https://cedr.dev/docs/monitor/setup).

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(monitor): attribute codex responses to their thread and repair sent hours
* build(banner): render the v0.5.1 release hero
* docs: changelog for 0.5.1
* chore(release): cedr 0.5.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.5.0...v0.5.1
</details>

## v0.5.0 (2026-10-30)

<img src="https://raw.githubusercontent.com/Sheernox/cedr/main/assets/releases/v0.5.0.png" alt="cedr v0.5.0: self-updating" width="770">

**v0.5.0** · 5 changes from 1 contributor

### Highlights
cedr now keeps itself up to date. `cedr update` installs the latest release after checking it against the release's SHA-256 checksums and test-running the new binary, and once a day cedr does the same in the background. It never updates itself in CI, and an install from `cargo install` or in a directory you cannot write to tells you how to update instead. cedr also sends anonymous usage data, so we can see which commands, platforms and agents matter: the first run says what is sent, and `cedr telemetry off` turns it off. **Upgrade step:** this is the last manual upgrade. Download 0.5.0 as before and replace your `cedr`; from here on it updates itself.

### Features
- **`cedr update`** finds the latest stable release, downloads this platform's archive, checks it against `SHA256SUMS`, confirms the new binary starts and reports the right version, then swaps it in (an atomic rename on Linux and macOS; on Windows the old binary is moved aside and back on failure). `--check` only reports, `--version X.Y.Z` installs a particular release, older ones included, and `--format json` prints the result for scripts. Contract: [docs/update.md](https://github.com/Sheernox/cedr/blob/main/docs/update.md).
- **Daily background update**, on by default: at most once a day a command starts the check in the background, never delaying it, and the next command prints `cedr: updated to 0.5.x`. It only moves forward to a stable release. Turn it off with `cedr update --auto off` or `CEDR_NO_AUTO_UPDATE=1`; a failed update shows in `cedr doctor`, whose version check now points at `cedr update`.
- **Anonymous usage data**: each command records its name, exit code, duration, the cedr version, OS and architecture, which coding agents have their settings folder on the machine, and a few counts, with a random install ID that is not linked to you or your account. Never arguments, paths, repo names, error text or code. Events are sent in the background at most once an hour. `cedr telemetry status` shows what is on; `cedr telemetry off`, `CEDR_TELEMETRY=0` or `DO_NOT_TRACK=1` turn it off, and `off` deletes the install ID and anything not yet sent. Every field: [cedr.dev/docs/cli/telemetry](https://cedr.dev/docs/cli/telemetry); contract: [docs/telemetry.md](https://github.com/Sheernox/cedr/blob/main/docs/telemetry.md).

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(cli): self-update with cedr update and opt-out anonymous telemetry
* docs(agents): open every changelog entry with a hero image of the release
* build(banner): render release banners alongside the readme banner
* docs: changelog for 0.5.0
* chore(release): cedr 0.5.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.4.2...v0.5.0
</details>

## v0.4.2 (2026-10-30)

**v0.4.2** · 4 changes from 1 contributor

### Highlights
Release archives are named by operating system and architecture instead of the Rust target triple: `cedr-linux-x86_64.tar.gz`, `cedr-linux-arm64.tar.gz`, `cedr-macos-arm64.tar.gz`, `cedr-macos-x86_64.tar.gz` and `cedr-windows-x86_64.zip`, each unpacking to a folder of the same name. The GitHub Action downloads the new names; earlier releases keep their old ones. Release notes are now this changelog's entry for each tag.

### Fixes
- Archive names no longer carry the target triple's `unknown`, `apple` and `pc` vendor fields.
- Each GitHub release now publishes its changelog entry instead of a generated one-line compare link.

<details>
<summary>Full changelog</summary>

#### What's Changed
* ci(release): publish each tag's changelog entry as its release notes
* build(release): name archives by os and architecture
* docs: changelog for 0.4.2
* chore(release): cedr 0.4.2

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.4.1...v0.4.2
</details>

## v0.4.1 (2026-10-30)

**v0.4.1** · 5 changes from 1 contributor

### Highlights
Fixes from running the GitHub Action, the hourly push timer and Sync end to end on real repos, Linux and Windows. No upgrade step; if you pinned the action, move to `Sheernox/cedr@v0.4.1`.

### Fixes
- `cedr sync` no longer writes settings files that hold only empty lists when a repo has no permissions or hooks, and says once, instead of per entry, when MCP servers, permissions and hooks reach no agent.
- `cedr monitor push` checks its organization and key before reading any log, so a machine with nowhere to send counts says so at once.
- Scheduled pushes start up to ten random minutes late, so machines do not all push on the hour, and Windows no longer leaves the task XML in the home folder.
- `cedr outdated --format github` puts each annotation on `.cedr/guard.lock` instead of the workflow file.

<details>
<summary>Full changelog</summary>

#### What's Changed
* fix(sync): write no empty settings files, and note unused servers once instead of per entry
* fix(monitor): check where a push goes before reading logs, spread scheduled pushes, and tidy the windows task
* fix(guard): put cedr outdated annotations on the lock file instead of the workflow
* docs: changelog for 0.4.1
* chore(release): cedr 0.4.1

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.4.0...v0.4.1
</details>

## v0.4.0 (2026-10-30)

**v0.4.0** · 14 changes from 1 contributor

### Highlights
Two new tools and a checkup. **Sync** keeps one agent setup in `.cedr/` and writes every agent's own files from it (AGENTS.md, Claude Code, Codex, Cursor, Gemini CLI, Copilot, opencode and Antigravity), fails CI on drift, and applies your organization's rules. **Monitor** reads each coding agent's local logs and plan readings and reports tokens, spend at API list prices, cache use, sessions, errors and plan limits, and sends counts (never prompts or code) to the app's Monitor page. **`cedr doctor`** checks everything cedr needs and prints the fix for each problem. Guard now reads all eight agents' configs and shows what a newer server version would change before you take it. No upgrade step: existing routes, history and locks are unchanged.

### Fixes
- Monitor's push reads its organization only from your own `~/.config/cedr/monitor.toml` or `routes.toml`, never from a repo's `.cedr/routes.toml`, so a cloned repo cannot choose where your API key goes.
- Claude Code tool calls written without a timestamp are counted in the hour they happened instead of at 1970.

### Features
- **`cedr sync`.** `init` imports a repo's existing agent files into `.cedr/` (replacing literal secrets with `${NAME}` references); `cedr sync` compiles rules, skills, MCP servers, permissions and hooks into each agent's native files, merging settings files instead of replacing them; `check` fails on drift, hand edits and broken org rules (CS001-CS105), with `--format github`; `pull` vendors org rules into `.cedr/org-rules.json`; `push` reports each repo to the app's Sync page. ([docs](docs/sync.md), [guide](https://cedr.dev/docs/sync))
- **`cedr monitor`.** Incremental collectors for Claude Code, Codex, Gemini CLI, Copilot CLI, opencode, Muse Code and Antigravity into a local store; reports by model, agent, project, day, hour, session or effort; `sessions`, `limits` (projection and outlook per plan window), `sources`, `push` (hourly counts to the app) and `schedule` (an hourly user timer on Linux, macOS and Windows). ([docs](docs/monitor.md), [guide](https://cedr.dev/docs/monitor))
- **`cedr doctor`.** Checks the CLI version, API key and organization, Route, MCP registrations, Monitor's collectors and schedule, and Sync and Guard in the current repo, each with its fix; `--format json` for agents. ([docs](docs/doctor.md))
- **`cedr outdated`.** Shows newer versions of pinned npm servers and what each would change (tools, descriptions, schemas, hosts, capabilities) without installing or running anything; `cedr push --updates` sends them to the Guard page. ([docs](docs/design.md#updates))
- **Guard reads every agent.** Copilot, opencode and Antigravity MCP configs and the Gemini, Cursor, Copilot and opencode skill folders are linted, locked and verified like the rest. ([docs](docs/design.md#discovery))
- **GitHub Action.** New inputs `sync`, `sync-fix` (a scheduled pull request that repairs Sync drift) and `outdated`; `push-org` also reports Sync and server updates. The action is now named `cedr`.
- **MCP tools.** `cedr mcp` adds `sync_check`, `sync_plan`, `monitor_report`, `monitor_limits`, `monitor_sources` and `doctor`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs: add the sync, monitor and doctor design contracts
* feat(monitor): add the shared api price table
* docs(guard): contract every agent's config files, cedr outdated and update reports
* docs(monitor): state the per-row counter ceiling and the app's per-member caps
* feat(monitor): read every coding agent's local usage into a store, report it and push hourly counts
* fix(monitor): send counts the app accepts, read the org only from the person's own config, and explain every flag
* fix(monitor): place untimed records at the file's last time instead of the epoch
* feat(sync): compile agent setup and diagnose local configuration
* fix(sync): retain invalid-source findings and native import notes
* fix(sync): keep front matter on the first line of generated rules
* docs(sync): state the default targets and when doctor goes online
* feat(guard): discover all clients and report npm surface updates
* docs: changelog for 0.4.0
* chore(release): cedr 0.4.0

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.3.0...v0.4.0
</details>

## v0.3.0 (2026-10-30)

**v0.3.0** · 9 changes from 1 contributor

### Highlights
Guard is back, in preview. Check the skills and MCP servers your agents load on every pull request with the new GitHub Action, keep all of Guard's files in `.cedr/`, tune lint per repo with `.cedr/guard.toml`, and send each repo's pins and findings to the app's new Guard page with `cedr push`. Upgrade step: run `cedr lock` once in each locked repo; it moves `cedr.lock` to `.cedr/guard.lock` (0.3.0 still reads the old path). The hosted MCP server moved to `https://mcp.cedr.dev/mcp`.

### Fixes
- Findings, registry errors and config parse errors no longer show a URL's user info, query or fragment, and parse errors no longer quote the offending line.
- A skill folder that links outside the repo is reported as CG010 and skipped, instead of stopping the whole run.
- `cedr lock` writes through a temporary file and never writes through a link that leaves the repo.
- Piping output into a command that exits early (`cedr route history | head`) ends quietly instead of panicking.
- Every flag has help text, and a missing `routes.toml` points at a starter file.

### Features
- **GitHub Action.** `uses: Sheernox/cedr@v0.3.0` installs a released `cedr` checked against `SHA256SUMS`, then runs `cedr lint` and `cedr verify` with findings as pull request annotations. Inputs: `version`, `path`, `strict`, `verify` and `push-org`. ([docs](docs/design.md#github-action), [guide](https://cedr.dev/docs/guard#check-every-pull-request))
- **`--format github`.** `cedr lint` and `cedr verify` print GitHub Actions workflow commands with a summary line. ([docs](docs/design.md#lint-rules))
- **`.cedr/` repo files and `.cedr/guard.toml`.** The lock lives at `.cedr/guard.lock` next to `.cedr/surfaces/`. `guard.toml` adds skill folders and skips lint rules everywhere or under some paths; `verify` is never suppressed. ([docs](docs/design.md#repo-files))
- **`cedr push`.** Sends a repo's pinned skills and servers, its lint findings and its drift from the lock to your cedr.dev organization's Guard page. It never sends file contents, env values, launch commands or URL queries; in CI, `--org` alone never reads the checkout's config. A list cut to the app's limits prints a warning. ([docs](docs/design.md#push))
- **Old text in `cedr diff`.** Description and schema changes carry `before`, and text output prints it on a `was:` line. ([docs](docs/design.md#diff))
- **`cedr completions <shell>`.** Completion scripts for bash, zsh, fish, PowerShell and Elvish, plus examples in `cedr --help`.

<details>
<summary>Full changelog</summary>

#### What's Changed
* docs(guard): contract the .cedr/ repo files, guard.toml, CG010, github annotations, cedr push and the action
* feat(guard): keep guard files in .cedr/, add guard.toml, CG010, github annotations, cedr push and the action
* docs(guard): describe the .cedr/ lock, cedr push and the github action in the readmes
* fix(guard): redact url secrets in findings, keep lock writes inside the repo, and stop ci config redirecting the push key
* fix(cli): keep url secrets out of registry and toml errors, explain every flag, and end quietly on a closed pipe
* fix(guard): match the app's 2 MiB push limit and record its per-org storage cap
* feat(guard): warn when cedr push cuts a list to the app's limits
* docs: changelog for 0.3.0
* chore(release): cedr 0.3.0

Changes land in the cedr.dev source tree and arrive here together in one export commit, so this release has no pull requests of its own.

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.2.0...v0.3.0

</details>

## v0.2.0 (2026-10-30)

**v0.2.0** · 4 changes from 1 contributor

### Highlights
Try new model versions on small work before they take everything. Let a cheap model draft and a judge decide whether the draft stands or goes to a stronger model. Give a change the council blocked one round to answer before the gate stands. See how every route and council performs, with time to verdict, trial results and revision outcomes. Update every machine to 0.2.0 before using routes from cedr.dev: 0.1.0 rejects the new route fields.

### Fixes
- A route file without an `[evaluation] last` date no longer warns that it is stale.
- A pick that keeps the work no longer reports a run id that nothing records.

### Features
- **Preview versions.** With `[evaluation] models` set, a model version it doesn't list only takes `--size small` picks (`preview = "trial"`, the default), so it builds a track record before medium and large work moves to it; `hold` keeps it off every pick and `use` always takes the newest. Such picks show ` (preview)` in their reason and get their own row in stats. ([docs](docs/route.md#preview-versions), [guide](https://cedr.dev/docs/route#drafts-judges-and-new-models))
- **Cascades.** A route can name a `judge` route and an `escalate` route. Pick the judge with `cedr route pick <judge> --judges <draft pick>`; it replies `ACCEPT` or `ESCALATE: <reason>`, and an escalation is picked with `--escalates <draft pick>`. All three picks share one run in history. ([docs](docs/route.md#cascade))
- **Council revision rounds.** Councils set `rounds` (0 to 3, default 1). A blocked merge with a round left reports `next: revise` and writes one revision brief with every finding, most severe first and dissent kept (`cedr council merge --format brief`); review again with `--round 2`. ([docs](docs/council.md#critique-and-revise))
- **Council records and stats.** Council plans share one run id; `cedr council merge --run <id>` records the gate, round and finding counts (never findings) and syncs them to cedr.dev. `cedr council stats` reports passes, blocks, revisions and passes after revision. ([docs](docs/council.md#record))
- **Richer route stats and history.** `cedr route stats` adds `--since`, trial rows, median minutes to a verdict, and judged and escalated counts for cascades; `cedr route history` lists recent picks and council results. ([docs](docs/route.md#history-and-verdicts))
- **`cedr route import`.** Converts a T3 Code delegation `routing.toml` into a `routes.toml`, refusing fields it does not know. ([docs](docs/route.md#import))
- **MCP tools.** New `route_stats`, `route_history` and `council_stats`; `route_pick` takes `judges` and `escalates`, and `council_merge` takes `rounds`, `round` and `run`. ([docs](docs/route.md#mcp-tools))

<details>
<summary>Full changelog</summary>

#### What's Changed
* feat(route): hold unevaluated model versions, add judged cascades and council revision rounds
* docs(route): contract linked cascade and council runs, council records, richer stats and import
* feat(route): link cascade and council runs, record council results, add history, richer stats and import
* chore(release): cedr 0.2.0

Changes land in the cedr.dev source tree and arrive here together in one export commit ([`1e6947f`](https://github.com/Sheernox/cedr/commit/1e6947f)), so this release has no pull requests of its own.

**Full Changelog**: https://github.com/Sheernox/cedr/compare/v0.1.0...v0.2.0

</details>

## v0.1.0 (2026-10-29)

**v0.1.0** · first release

### Highlights
Route picks the coding agent, model and effort for each kind of work, balanced by the room left on each plan you pay for. Council turns several vendors' reviews into one gate. Prebuilt binaries for Linux, macOS and Windows.

### Features
- **`cedr route`.** Picks from `routes.toml` with route tags, local history, verdicts, stats and sync with cedr.dev. ([docs](docs/route.md))
- **`cedr council`.** Plans a multi-vendor review and merges the reports into one gate with a quorum and a blocking severity. ([docs](docs/council.md))
- **`cedr mcp`.** The same tools over MCP on stdio. ([docs](docs/route.md#mcp-tools))

<details>
<summary>Full changelog</summary>

**Full Changelog**: https://github.com/Sheernox/cedr/commits/v0.1.0

</details>
