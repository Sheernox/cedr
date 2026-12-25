# Switches: design contract

A switch turns a whole product off, so agents stop using it without anyone editing routes or agent instructions. Products that can be switched: `route`, `council`, `compare` and `bench`, the ones agents start by themselves or that spend money when they run. Guard, Sync and Monitor have no switch: a check that quietly stopped checking would pass whatever it was there to catch.

A product is on unless this machine or its organization has it off. Switching it on in one place never overrides the other.

## Where they live

- **This machine:** `[switches]` in `$XDG_CONFIG_HOME/cedr/cli.toml`, written by `cedr switch`. `council = false` is off; a missing key is on. A product name this version does not know is ignored. A file that cannot be read, or a value that is not a boolean, is an error for every command below, since going on could run what the person switched off.
- **The organization:** set in the cedr.dev app by its owners and admins, for every machine whose `[sync]` names that organization, on every plan and with either `[sync] routes` mode.

`routes.toml` has no switches, so neither a repository's routes nor shared ones can change them.

## `cedr switch`

`cedr switch [route|council|compare|bench] [on|off] [--format text|json]`

Without a product it shows all four, with one only that product, and with `on` or `off` it changes this machine first. It asks the app for the organization's switches each time. Exit 0, or 2 on a usage or I/O failure. JSON is a list, one row per product shown:

```json
[{"product": "council", "on": false, "machine": true, "org": {"id": "acme", "on": false}}]
```

`on` is the result, `machine` this machine's own switch, and `org` the organization's (null without `[sync]`).

## What off does

| Product | While it is off |
|---|---|
| `route` | Every route that is not a council keeps its work: `route pick` exits 1, or 4 where the orchestrator lacks a grant the route needs ([route.md](route.md#grants)). `route wait` ends at once. `route manual` still tags a model the user named |
| `council` | `council plan`, and `route pick` on a council route, name no member and exit 1. `council run` exits 2, so CI never reads a council that did not meet as a gate. `council merge` still merges reports already written |
| `compare` | `compare run` exits 2 and starts nothing. Everything that only reads or plans still works |
| `bench` | `bench run` exits 2 and starts nothing |

A pick or council plan stopped by a switch has `"off": "route"` or `"off": "council"` in its JSON (null otherwise), and a `reason` such as `Council is switched off on this machine and for acme`. The reason names no command that switches the product back on, because agents read it and that choice is the person's. Agents are told the same by the MCP server's instructions, the `route_pick` and `council_plan` tools and `cedr council skill`. No MCP tool changes a switch. Nothing off is recorded as a pick, but the automatic sync still starts.

`cedr status` lists what is off in `off`, with those rows plus their `reason`, and `cedr doctor` in `cli.switches`.

## Asking the app

`GET /switches?org=<slug>` with the API key of [route.md](route.md#sync) returns:

```json
{"org": "acme", "off": ["council"]}
```

`off` names products; ones this version does not know are ignored. A pick, council plan, `route wait`, `compare run` or `bench run` asks before it answers when the last request is a minute old, and waits at most 2 seconds, so a switch in the app reaches every machine within a minute. An organization's answer is kept in `$XDG_STATE_HOME/cedr/org-switches.json`. When the app does not answer, the last answer applies, a warning says so, and the next request waits a minute. An app without the endpoint (404), and someone who is no longer a member (403 `not_a_member`), leave nothing switched off.

`compare run` and `bench run` need nothing from `routes.toml`, so when it cannot be read they warn and go by this machine's switches alone.

`cedr switch` and `cedr route sync` (unless `--push-only`) ask at once. With `[sync] auto = false`, only those two ask. Without an API key nothing is asked. `cedr status` and `cedr doctor` go by the last answer.
