# Cedr Council: design contract

The frozen contract for `cedr council` and its MCP tools. A change to any shape below lands here first, then in the code. Council reuses Route's config, readings and pick ([route.md](route.md)); it adds a quorum, a report format and the merge that turns several reviews into one gate.

## Scope

`cedr council run` starts reviewers and merges their reports for a person running the CLI. Orchestrators can still use `cedr council plan` to name the members, start each review themselves, then use `cedr council merge` to decide the gate. When the gate blocks with a revision round left, the merge prepares a revision brief for the change's author. The GitHub Action, the app and posting comments are out of scope.

## Config

A council is a route with `council = true`. It may set `quorum`, the fewest members whose reports must be merged before the council can pass: default 2, or the number of regular members when there are fewer; `block`, the least severe finding that blocks: `P0`, `P1` (default), `P2` or `P3`; and `rounds`, how many times a blocked change goes back to its author for revision before the gate stands: 0 to 3 or `"unlimited"`, default 1. `rounds` counts revisions, not reviews: the first review plus `rounds` revisions makes `rounds + 1` reviews at most. Validation fails when a council's candidates are all spares, when `quorum` is below 1 or above the number of regular members, when `rounds` is outside 0-3 or `"unlimited"`, or when any of them is set on a route that is not a council.

Like any route, a council may set its own `thresholds` and `harness_thresholds` (route.md, Thresholds), which decide which members are eligible, and a member may set `sizes`, the work sizes it reviews, so large changes can get more reviewers than small ones. `sizes` must leave at least the quorum of members for every size; validation fails otherwise, since a council with too few members could never pass that work.

```toml
[routes."review.council"]
council = true
quorum = 2
block = "P1"
rounds = 1
role = "review"
candidates = [
  { target = "codex/sol", effort = "high" },
  { target = "claude/opus", effort = "high" },
]
```

## Council settings

- `rounds`: 0 to 3, or the string `"unlimited"`. Default stays 1 for hand-written files.
- `fixes = "agent" | "ask"`, default `"agent"`: who acts on blocking findings.
- `advisory = "apply" | "follow-up" | "ask"`, default `"apply"`: what happens to findings below the blocking level.
- `spares = "all" | "quorum"`, default `"all"`: how many spares step in.
- `strict = true | false`, default `false`: text reports must end with the end marker to count (see Strict mode). Set on a route that is not a council, it is a validation error.
- A candidate may set `spare = true`. A spare on a non-council route, or on `self`, is a validation error.
- `focus = "security"`, default unset: the run brief and `cedr council skill --focus security` add the security checklist (see Procedure). Any other value, or `focus` on a route that is not a council, is a validation error. Plan JSON gains `"focus"` (the string, or null).
- A member may set `requires` (route.md, Grants): on a machine without the grant it is skipped as `ungranted:<grant>`, which makes it a vacancy a spare may fill. Spares are seated only when they hold their own `requires`. A council's route-level `requires` is a validation error, since a council has no `self` to gate.
- A member or spare may set `share = ["<harness>", ...]`: other plans of its harness's `account` group (route.md, Accounts) that may take this seat with the same model name. See Shared seats. A `share` on a route that is not a council or on `self`, an empty list, an unknown harness, one outside the group, or a harness named twice (the seat's own included) is a validation error.
- Spares do not count towards `quorum` validation (quorum must be within the regular members) or the `sizes` shortfall check. The default quorum is over regular members.

## Plan

With Council switched off ([switches.md](switches.md)) a plan names no member, records nothing, has `"off": "council"` in its JSON and exits 1. Merging reports already written still works.

`cedr council plan <route> [--size small|medium|large] [--avoid H]... [--member H/M]... [--no-record] [--format text|json|t3]` runs Route's pick on a council route (an error for any other route) and records each member's pick. Every member pick shares one new run id (route.md, History). `--no-record` records nothing, for a question that will not be merged. Text and `t3` output are the pick's, followed by `quorum <n>: <eligible> eligible, run <run>`. JSON is the pick JSON plus `"quorum": n`, `"quorum_reachable": bool` and `"run": "r-..."`. Exit 0 when the eligible members reach the quorum, 3 when some are eligible but fewer than the quorum (start them anyway; the merge will report the council incomplete), 1 when none are, 2 on error.

A spare stays out unless a regular member cannot take this review. A vacancy is a regular member that takes this size but is avoided, ungranted, unresolved, or whose plan state does not take this size (including absent, not installed, conserve for this size, out). A member whose `sizes` leave out this size is not a vacancy: it chose not to review.
- `spares = "all"`: one spare per vacancy. `spares = "quorum"`: only enough to bring eligible members up to the quorum.
- Order: as listed, preferring a vendor not already among the delegates. A spare must itself take this size and state; otherwise try the next. Pair each spare with a vacancy in vacancy order.
- JSON: each delegate gains `"spare_for": "<harness>/<family or model of the vacant member>"` when it is a spare (omit otherwise). The plan gains `"fixes"`, `"advisory"`, `"rounds"` (number, or null for unlimited) and `"strict"` (bool).
- When the route is strict, text and t3 output end with `strict: ask each member to end its reply with the line "End of review."`.
- Text and t3 output: a line `  spare for <member>` after a spare's delegate line.
- Shared seats: a member with `share` is one seat, taken by its own harness or one of the shared plans. Each plan is checked as a member is (avoided, resting, ungranted, unresolved, excluded, or a plan state that does not take this size). A shared plan is also skipped as `<plan>=seated` when another seat names it as its own target, or already runs it, on the same model, so no plan reviews a change twice. The account group's strategy chooses among the eligible plans, then rank as on a route (route.md, Accounts); a session binding plays no part. The delegate's reason is `council`, or `council:fallback:<plan>=<why>,...` when some plans could not take it, followed by any strategy note, such as `council (fill-first claude)`. The seat is a vacancy only when no plan can take it; its `skipped` entry then joins every plan's reason with commas.
- `--member <harness>/<model>` (repeatable; MCP `members?`): plan exactly these. A member in the candidates, or a plan a seat shares with, keeps that seat's effort, `requires` and `modes`; otherwise no effort. A named member is that harness alone: it shares its seat with no plan. An unknown harness is a usage error (exit 2). One that is unavailable goes in `skipped` and is never replaced: no spares run with `--member`. Same exit codes and quorum as a normal plan.
- Warning (in the plan's `warnings`, never an error, exit code unchanged): when one vendor alone could reach the quorum among the delegates. Council uses the harness's `account` group as its vendor when set. Otherwise it uses the harness id with any `-api` suffix removed. Text: `quorum <n> can be reached by <vendor> alone; different vendors miss different things`.

## Run

`cedr council run <route> [--size small|medium|large] [--base REF | --diff RANGE] [--head REF] [--member H/M]... [--grant H=GRANT]... [--timeout SECS] [--require-api-keys] [--out DIR] [--report-json FILE] [--format text|json|github|sarif|gitlab]`

- `--grant <harness>=<grant>` (repeatable) adds a grant for this run only, on top of the machine's, for CI where no user file exists. An unknown grant is a usage error (exit 2).
- A member seated with `requires` runs with its harness's `grant_options` (route.md, Grants). For Codex the option `cyberAccessProgram` becomes `--cyber-access-program <value>`; options a harness's adapter cannot pass are reported on stderr and the member is skipped rather than run without them.
- A member whose reply is a decline (see Reports) is declined: it does not count towards quorum and is never replaced in the same run, since a refusal is not a reason to send the same request to another model. The decline is saved as the member's report, and the merge is `incomplete` when the remaining reviewers fall short of the quorum. Spares fill only the vacancies the plan finds before any member runs, ungranted members included.

- Plans and records one run using the same rules as `council plan`. The `claude` and `codex` harnesses are supported. A harness with no headless adapter is skipped and reported on stderr. Spares fill those seats according to the route's policy. With explicit `--member` selections, skipped members are never replaced.
- Gives every member the same brief with the Council procedure, the diff and the text report format. By default the diff is from the merge base of `HEAD` and the default branch (the local `origin/HEAD` ref, falling back to `main`) to `HEAD`. Use `--base REF` to choose another base, or `--diff A..B` or `--diff A...B` to supply the exact range. Use `--head REF` to review another commit. This replaces `HEAD` in the default diff and selects the commit exported for reviewers. An explicit `--diff` still takes its exact endpoints. Reviewers inspect committed files in independent temporary exports that are removed after the run, including on Ctrl-C.
- Starts the members in parallel with their installed CLIs, using Claude's plan permission mode and Codex's read-only sandbox. Each CLI uses its own sign-in or the vendor's API key from the environment. With `--require-api-keys`, a member without its CLI on PATH or a nonempty `ANTHROPIC_API_KEY` (Claude) or `OPENAI_API_KEY` (Codex) is skipped and reported before seating spares. The per-member timeout is 900 seconds by default. The selected providers receive the review brief and diff. A timed-out or failed reviewer does not count towards quorum.
- Saves replies as `<out>/<harness>-<model>.md`. Characters outside ASCII letters, digits, period, underscore and hyphen are percent-encoded in filenames. Pre-existing report files are refused. If `--out` is omitted, a new temporary report directory is kept and printed on stderr.
- Always asks for `End of review.` and merges in strict mode, recording the gate against the plan's run id, which is printed on stderr. Text, JSON, GitHub, SARIF and GitLab output match [Merge](#merge). Use `--report-json FILE` to also save the merged JSON alongside any stdout format. The file must not exist. A block with revision rounds left saves `revision-brief.md` in the output directory and prints its path on stderr. The runner leaves the change to its author.

Exit codes follow merge: 0 pass, 1 block, 3 incomplete, 2 error. With Council switched off it starts nobody and exits 2 ([switches.md](switches.md)).

## GitHub Action

Set `council` to a Council route from your repository's `.cedr/routes.toml`. The action runs Council on same-repository pull requests, pushes and manual dispatches. Fork pull requests are skipped with a notice. Use a checkout with `fetch-depth: 0` so the review can resolve both commits. On a pull request, the action reviews its head commit against its base branch. Set `council-base` to override the base. On pushes and manual dispatches the CLI uses its usual base unless overridden.

Install the `claude` and/or `codex` CLI in your workflow and pass each one's API key from a workflow secret. cedr reports skipped members and seats eligible spares according to the route. Each run spends at the vendors' API prices. `council-timeout` limits each reviewer to 900 seconds by default.

The same merged report supplies the annotations and the job summary. A blocked or incomplete Council fails the job. With `council-comment: true` (the default), the action uses the workflow's GitHub token to submit one comment review on the pull request. Finding groups whose line appears on the head side of the diff get one inline comment each. Other groups appear in the review body. A new review marks previous cedr Council review bodies superseded. Posting failures warn in the log and the merged result still decides the job. The workflow needs `pull-requests: write` for review posting. The runner needs Bash and jq, plus the GitHub CLI to post reviews.

```yaml
name: Council
on: pull_request
permissions:
  contents: read
  pull-requests: write
concurrency:
  group: council-${{ github.event.pull_request.number }}
  cancel-in-progress: true
jobs:
  council:
    if: github.event.pull_request.head.repo.full_name == github.event.pull_request.base.repo.full_name
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09 # v5.1.0
        with:
          fetch-depth: 0
          persist-credentials: false
      - run: npm install --prefix "$RUNNER_TEMP/council-cli" @anthropic-ai/claude-code @openai/codex
      - run: echo "$RUNNER_TEMP/council-cli/node_modules/.bin" >> "$GITHUB_PATH"
      - uses: Sheernox/cedr@vX.Y.Z
        with:
          council: review.release
        env:
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
          OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
```

Replace `review.release` with your configured route and `vX.Y.Z` with the [latest release](https://github.com/Sheernox/cedr/releases/latest).

A runner has no user file, so it holds no grants. When your security council's members need them and your API keys' accounts hold that access, set `council-grants` to space-separated `<harness>=<grant>` pairs (for example `claude=cyber.defense codex=cyber.defense`); each becomes a `--grant`.

## Reports

One report per member, in either form:

- JSON: `{"member": "<harness>/<model>", "pick": "p-...", "score": 8, "findings": [{"file": "src/a.rs", "line": 12, "severity": "P1", "claim": "...", "scenario": "...", "cwe": "CWE-89"}]}`. `pick`, `score`, `scenario` and `cwe` are optional; `findings` may be empty (reviewed, nothing found). `cwe` is `CWE-` and 1 to 5 digits; anything else is an error. `{"member": "...", "declined": "<reason>"}` is a decline: the member could not review (its safeguards refused, or its access does not cover the change); `findings` and `score` must then be absent, and the reason is one line of at most 200 characters.
- Declines in text: a line `Declined: <reason>` (any case, with the Markdown wrappers a finding line may have) makes the report a decline, unless the report also has findings, which is an error. A decline is a complete report in strict mode without the end marker.
- A text finding may end with ` - CWE-<n>` after the scenario, or in place of it; it is read as `cwe`, not as the scenario.
- Text: lines of the form `<file>:<line> - <P0|P1|P2|P3> - <claim>` with an optional ` - <scenario>`, as review briefs ask for. The fields may be separated by a spaced hyphen, en dash (U+2013) or em dash (U+2014), or by ` | ` (a Markdown table row, its outer pipes dropped), with mixed separators accepted; a line may open with a list marker (`-`, `*`, `+`, `1.`, `1)`), headings and blockquote prefixes are removed, task-list boxes are removed, and backticks or bold around the location, severity or claim are dropped. A line `Score: <n>/10` sets the score; the last such line counts. A line `No findings.` (any case, bold or listed) says the member found nothing. Paths may contain spaces, and `file:line:column` uses the line and discards the column. Text severities are case-insensitive. Only paired Markdown wrappers are removed from locations; code quotes protect literal filename characters such as leading underscores. Separators inside a path are preserved by locating the severity field first. A separator-delimited severity marks a finding even when its location is invalid; invalid ranges, anchors or Markdown-link locations return an error instead of losing the finding. Other severity forms attached directly to a location, such as `file:12 (P1)` or `file:12 - P1: claim`, are errors, as are unparsed severity-prefixed lines and standalone severity labels, including headings or sub-bullets in a multiline finding. Comma and middle-dot separators next to a location and severity are refused; use a documented separator or JSON. Commentary that does not resemble a finding or severity label is ignored, including `file:12 (round-1 P1): fixed` and `I checked file:12 for P1 issues.`. A direct severity next to a location, such as `` `file:12` P1: fixed ``, is still a malformed finding and must use prose without that shape. Verification prose such as `The round-6 P1 at file:12 is fixed.` and `Verified P1 fix in file:12.` is commentary, as are quoted revision-brief headings without finding fields. Prefer `file:12 fixed - reason` when confirming a fix. Severity names in path segments (such as `src/p1/a.rs`) are not labels. Explicit finding labels (including numbered `Finding 1:` labels) and location-led sentences naming a severity are malformed findings, except for the documented fixed or rebutted replies and prior-round parentheticals. Other lines are ignored. The member comes from the argument (`<member>=<path>`).

A text report without findings must explicitly indicate a completed review: it is an error (exit 2, naming the file) when it is empty or whitespace, or when it has no findings, no valid score and no `No findings.` line, since a failed or cut-off reply is not a clean review. A line with a separator-delimited severity field (`P0` to `P3`, case-insensitive) that cannot be read as a finding is an error naming the file and its line number, never a dropped finding. A report containing findings does not require a score: these completion checks only reject empty or unrecognizable replies and cannot detect truncation after findings started. Reviewers should end with the requested score. Strict mode detects truncation: a text report must then end with the end marker, and JSON is structurally complete once it parses. A JSON report with `"findings": []` is a complete, clean review.

`P0` is the most severe. A score is the member's own view of the change, from 0 to 10, and is shown but never decides the gate; a JSON score off that scale is an error. A report that cannot be read or parsed is an error, not an empty review. Reports are capped at 256 KiB each.

### Strict mode

A strict merge (`--strict`, or `strict = true` on the route) knows a report is whole only when it is JSON, a valid decline (see Reports; it is complete but adds no reviewer), or when its last non-empty line is the end marker, `End of review.`, in any case, with or without the period, and with the Markdown wrappers a finding line may have (list marker, blockquote, bold or backticks). A `Score:` line just before the marker is still the reply's last score line. Any other text report without the marker may have been cut off, so it is an incomplete report for its member:

- Its findings still merge and can block the gate.
- Its member is not a reviewer: it does not count towards the quorum and has no score. When the whole reports reach the quorum and nothing blocks, the gate passes, as when a member is absent; otherwise it is `incomplete`, exit 3.
- The merge names the member, so its report can be retrieved again.

When the merge is not strict, the marker changes nothing about the gate.

## Merge

`cedr council merge [--route R] [--run RUN] [--author-pick ID] [--quorum N] [--block P0|P1|P2|P3] [--rounds N] [--round N] [--previous FILE] [--strict] [--no-record] [--format text|json|brief|github|sarif|gitlab] <report>...`, where each report is `<path>` (JSON) or `<member>=<path>` (text, or JSON whose own `member` is then overridden). `-` reads one report from stdin. The quorum, blocking severity and rounds come from the flags, else the route's `quorum`, `block` and `rounds`, else 2, P1 and 1. `--round` is the review being merged: 1 (the default) for the first, 2 after one revision, and so on, up to `rounds + 1`. With numbered rounds, a later `--round` is a usage error (exit 2) and nothing is recorded, because the gate already stood; a new review of the change starts a new run.

`--author-pick ID` names a recorded Route pick whose work this council reviewed. A pass records `accepted` on review 1 and `reworked` on a later review. A block at the end of the allowed rounds records `rejected`. An incomplete merge, a block with rounds left, or a stalled merge before the round limit leaves the pick unjudged. Existing verdicts are preserved. The note is `council <run id>`, using `--run` when set and the recorded merge id otherwise. An unknown pick or combining `--author-pick` with `--no-record` is a usage error (exit 2).

1. Findings are grouped by file. Within a file, sorted by line, a finding joins the previous group when its line is at most 3 after that group's last line; otherwise it starts a new group.
2. A group's severity is the most severe of its findings, its line the lowest, and its members the distinct members that reported in it. Every finding is kept with its member, severity, line, claim and scenario: dissent is shown, never voted away.
3. Reviewers are the distinct members across all reports, findings or not, except declines: a declined member is not a reviewer, has no score, and is listed in `declined`.
4. Gate: `block` when any group is at or above the blocking severity, whoever reported it and however many reviewed; otherwise `pass` when reviewers reach the quorum; otherwise `incomplete`, a neutral result that is never a silent pass.

5. Next: `revise` when the gate blocks, is not stalled and rounds remain (or are unlimited); otherwise `done`.

Exit codes: 0 pass, 1 block, 3 incomplete, 2 error.

Text output starts with `council: <gate> (<reviewers> of quorum <n> reviewed, <block> and above block: <members>)`, then, when any member gave a score, `scores: <member> <n>/10, <member> no score`, then, in a strict merge, `incomplete report: <member> did not end with "End of review.", so it may be cut off and does not count; retrieve its report again` for each incomplete report, then one line per group, most severe first, then by file and line: `<severity> <file>:<line> [<members>] <claim of the most severe finding>`, followed by an indented `<member> <severity> :<line> <claim>` line for every finding when the group holds more than one. It ends with `next: revise (revision <round> of <rounds>): give the author the revision brief (--format brief), then review again with --round <round + 1>` or `next: done`.

JSON output:

```json
{"gate": "block", "quorum": 2, "block": "P1", "round": 1, "rounds": 1, "next": "revise", "stalled": false, "spares": {}, "brief": "...",
 "reviewers": ["claude/claude-opus-5-5", "codex/gpt-6.1-sol"],
 "scores": {"claude/claude-opus-5-5": 8, "codex/gpt-6.1-sol": null},
 "groups": [{"file": "src/a.rs", "line": 12, "severity": "P1", "members": ["codex/gpt-6.1-sol"],
   "findings": [{"member": "codex/gpt-6.1-sol", "severity": "P1", "line": 12, "claim": "...", "scenario": null}]}]}
```

The other formats are local output only, one result per group at the group's file and lowest line, with the group's headline as the message and its reporting members named in it. `--format github` prints one workflow annotation per group (`::error` for P0 and P1, `::warning` for P2, `::notice` for P3; the title is the severity and its members). `--format sarif` prints the SARIF 2.1.0 shape from [design.md](design.md) with one rule per severity (`P0` to `P3`) and level `error`, `error`, `warning` or `note`. `--format gitlab` prints the GitLab Code Quality shape with severity `blocker`, `critical`, `major` or `minor`. Every format keeps the gate exit code.

`brief` is present only when `next` is `revise`. `scores` has every reviewer, null when it gave none. The JSON also has `"strict"` (bool), `"incomplete_reports"` (members, sorted; always empty when not strict) and `"declined"` (`{"<member>": "<reason>"}`, empty when none). Findings carry `"cwe"` (string or null). Text adds, after the incomplete-report lines, `declined: <member> (<reason>)` for each decline, and a group's line ends with ` <cwe>` when its most severe finding has one. SARIF results carry a finding's `cwe` as a `CWE-<n>` entry in `properties.tags`; GitLab issues add it to `description`. History records add `declined` (member names only, never reasons), written only when non-empty, and sync it.

- The last line that looks like a score is the only candidate: an off-scale last line gives no score, never an earlier one. Accept `Score: 7/10`, `**Score:** 7/10`, `## Score: 7/10`, `> Score: 7/10`, `Score: 7/10 (solid)`, `Score: **7**/10`, `Overall score: 7/10`, `| Score | 7/10 |`, `SCORE 7 / 10.`. Reject `score: 8/10 once the tests pass`, `score/a.rs:1 - P1 - x`, `score.rs:12 - P1 - 3/10 of the time`, and a list item `- Score: 7/10` only when it is not the last non-empty line of the reply (a quoted example). Normalize -0 to 0.
- `cedr council merge --previous <file>` (MCP `previous`): the JSON output of the previous round's merge. Stall: the gate blocks, the previous gate blocked, and every blocking group now matches a blocking group then (same file, lines at most 10 apart). A stalled merge has `next: done` and `"stalled": true` (false otherwise; always present in JSON), text `next: done (stalled: the same blocking findings returned, so this goes to a person)`, no brief.
- With `rounds = "unlimited"`, a merge at round 2 or later without `--previous` is a usage error (exit 2), because nothing could ever stop it. Numbered rounds without `--previous` just skip the check.
- Unlimited: `rounds` in merge JSON and in the history record is null, `next` is `revise` while blocked and not stalled, text says `revision <n> of unlimited`, the brief title says `(revision <n> of unlimited)`.
- JSON report gains optional `spare_for`. Merge JSON gains `"spares": {"<spare member>": "<member it stood in for>"}`: from report fields, plus, with `--run`, from that run's picks in local history (the pick record gains optional `spare_for`).
- Council history records carry optional `scores` (non-null only), `spares`, and `stalled` (written only when true), and sync them. Numbers and member names only: never files, lines or claims. `rounds` becomes nullable.

## Procedure

`cedr council skill [--focus security]` prints the Council procedure as plain Markdown (exit 0, text only). It describes independent reviews, acting on `fixes` and `advisory`, saving the previous merge and recording member scores, and tells reviewers to reply `Declined: <reason>` rather than a partial review when they cannot review. With `--focus security` (and in the brief of a council with `focus = "security"`) it adds a security checklist: authentication and authorization, injection, secrets and credentials, cryptography, server-side request forgery, deserialization, path handling, dependency and supply-chain changes, and data exposure in logs and errors; every finding needs an exploit scenario a reader could follow, and should name its CWE when one fits. The checklist asks reviewers to find and explain weaknesses in the change, not to write working exploits.

## Record

Unless `--no-record`, every merge that produces a gate appends a `council` record to Route's history (route.md, History) and prints nothing extra; `--run` names the plan's run (the `run` of `council plan`), and a run not in this machine's history is an error (exit 2). The merge JSON gains `"id": "c-..."` when recorded, null otherwise. Council records sync with picks and verdicts.

`cedr council stats [--route R] [--since YYYY-MM-DD] [--format text|json]` summarises recorded merges per route: `{"route", "merges", "pass", "block", "incomplete", "revised", "passed_after_revision", "blocking_findings_per_merge", "unlinked_merges", "runs"}`, where `merges`, `pass`, `block` and `incomplete` count merges, `revised` counts runs (not revisions) with a round 2 or later, `passed_after_revision` those runs whose last merge passed, and `blocking_findings_per_merge` the mean number of groups at or above each merge's `block`, rounded to 0.1. Text prints one line per route with the same counts, labelling the run counts `revised_runs` and `passed_after_revision_runs`.

`runs` counts each council run once, however many merges it took: `{"planned", "merged", "quorum", "passed", "blocked", "incomplete", "revising", "waiting"}`. `planned` counts the runs, `merged` those with at least one merge, and `quorum` those with a merge whose reviewers reached its quorum. Every planned run then has one outcome: `waiting` (no merge yet), `revising` (its last merge's `next` is `revise`), or its last merge's gate, `passed`, `blocked` or `incomplete`. A plan with no eligible member counts once its merge is recorded. Under `--since` a run belongs to the day it started. `unlinked_merges` counts merges recorded without `--run`, which belong to no run. A route with plans and no merges has a row too. Text prints the runs on a second line.

## Critique and revise

When `next` is `revise`, the orchestrator gives the change's author (the delegate that wrote it, or itself) the revision brief, the Markdown that `--format brief` prints and JSON carries as `brief`:

```markdown
# Council revision brief (revision 1 of 1)

Blocking: P1 and above. Fix each blocking group or rebut it with evidence; the others are advisory.
Fix only what this change needs; anything else goes on a follow-up list, not into this revision.
Reply with one line per group: `<file>:<line> fixed|rebutted - <reason>`.

## P1 src/a.rs:12 (codex/gpt-6.1-sol, claude/claude-opus-5-5)
- codex/gpt-6.1-sol P1 :12 <claim> - <scenario>
- claude/claude-opus-5-5 P2 :14 <claim>
```

Groups are in the merge's order (most severe first, then file and line); every finding is listed, so dissent reaches the author. The `--format brief` exit code is the gate's. After the revision the orchestrator plans the council again (fresh reviews; each member's brief adds the author's reply lines) and merges with the next `--round`. For numbered rounds, a gate that still blocks once `round` exceeds `rounds` stands: `next` is `done` and the change does not ship.

## MCP tools

| Tool | Arguments | Returns |
|---|---|---|
| `council_plan` | `route`, `size?`, `avoid?`, `models?`, `members?` | The plan JSON |
| `council_skill` | `focus?` | The procedure Markdown of `cedr council skill` |
| `council_merge` | `reports` (array of report JSON objects), `route?`, `run?`, `author_pick?`, `quorum?`, `block?`, `rounds?`, `round?`, `previous?` | The merge JSON (recorded) |
| `council_stats` | `route?`, `since?` | Council stats rows |

A gate of `block` or `incomplete` is a normal result, not a tool error. `council_merge` takes report objects, which are structurally complete, so it has no `strict` argument; a strict route still shows `"strict": true`.

Starting paid reviewers is a person's CLI command. There is no `council_run` MCP tool.
