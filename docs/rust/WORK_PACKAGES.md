# Work packages and agent instructions

Nothing here is dispatched yet (decision 2026-12-20: design first, agents later).
This file is what a coordinator (Claude, in a terminal) uses to cut work into pieces,
brief each agent and accept or reject what comes back.

## 1. Roles

| Role | Who | Does | Does not |
|---|---|---|---|
| Coordinator | Claude (this repo's session) | writes contracts, cuts packages, reviews diffs, runs gates, merges | write large features while agents are idle |
| Implementer x4 | Gemini via Antigravity CLI (`agy`), model `gemini-helium-xhigh`, `--effort xhigh` | one package each, in its own git worktree | touch files outside its package, change contracts |
| Local helpers x2 | Ollama on the notebook | mechanical work: unit-test boilerplate, i18n catalogue (en/pt-BR), docs, schema fixtures | design, GPU code, anything parity-critical |
| Advisor | Claude Opus (the `advisor` tool) | reviews contracts and briefs **before** dispatch and the result before merge | write code |
| Owner | willzmkv | decisions, real-hardware tests (phone, HiDPI, vcam in Zoom/Meet), accounts | |

## 2. Tooling facts (verified 2026-12-20)

* The old `gemini` CLI is dead (Google: "no longer supported, migrate to Antigravity"). The working
  route is `agy` 1.6.x: `agy -p "<prompt>" --model gemini-helium-xhigh --mode accept-edits --no-server`
  in the worktree directory. **Only `agy -p "..." --effort low --no-server` was actually run (it answered in 8 s); `--model`, `--mode accept-edits` and file editing are untested and must be proven on a throw-away worktree before the first real brief.** The model name already carries the effort level, so `--effort` is probably redundant with `-xhigh`.
* Models seen: `gemini-helium-{low,medium,high,xhigh}`, `gemini-4-neon-*`, `gemini-4-carbon-*`,
  `gemini-4-hydrogen-*`, `claude-opus-5-5-*`, `claude-sonnet-5-5-*`.
* **Quota is the schedule.** `agy usage` per account shows two buckets: *Gemini* (5-hour and weekly)
  and *Claude/GPT* (5-hour and weekly) which are separate. On 2026-12-20 the account on this Windows
  user had Gemini weekly at 3 % (resets 2026-12-19 21:53 -03) and Claude/GPT at 100 %.
  Rule: run `agy usage` before dispatching; if Gemini weekly < 20 % use a
  `claude-sonnet-5-5-high` model for that package or wait.
* Accounts: 4 Google accounts, one per Windows user (1 on the main user, 3 on the others).
  `agy` keeps its login in the user profile, so each account is run **as its own OS user**
  (`runas` / a second logged-in session). After the move to CachyOS each account must be signed in again with
  `agy login` (`--no-browser` prints a URL + code); the `AGY_ACCOUNT` environment variable exists in the binary and
  is probably the account selector once several are stored; verify before relying on it.
  **Credentials are never committed, copied between users, or put in prompts.**
* Ollama is installed on the Windows machine with no models; the local models live on the notebook.
  Reach them over the LAN (`OLLAMA_HOST=http://<notebook>:11434`) or by SSH; never expose the port beyond the LAN.
* `maestro-mcp` (`codex`, `gemini`, `claude` providers) is text-in/text-out and its `gemini` provider uses the dead CLI;
  do not use it for implementation.

## 3. Rules every agent receives (copy into every brief)

1. Work only in your worktree on your branch (`agent/<package>-<n>`). Never `git push`, never touch `main`.
2. Edit only the paths listed in your package. If you need a change elsewhere, stop and report it.
3. The contracts are `docs/rust/API.md` and `rust/crates/redcast-proto`. Do not change them; ask.
4. Every commit must pass: `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo test`
   for your crates, and the package's own acceptance test. Run them and paste the tail of the output in your final message.
5. No camera frames anywhere: not in tests, fixtures, logs, screenshots, docs. Use the synthetic corpus.
6. Never log, print or store a network-camera URL; use `redact`/`label`.
7. No network access at runtime except what the package says. No new dependency without listing it,
   its licence (must be GPL-3.0-compatible) and why in the final message.
8. Prefer boring Rust: no `unsafe` unless the package allows it, no macros for their own sake, `thiserror` for errors.
9. Write the tests first for logic; for UI write `.slint` previews and screenshot tests with the headless renderer.
10. Final message format: what you did, files touched, gate output, open questions, anything you were unsure about.

## 4. Brief template

```
ROLE: implementer for package <ID> of RedCast (Rust port). You are alone in this worktree.
GOAL: <one sentence>
READ FIRST: docs/rust/ARCHITECTURE.md (sections <n>), docs/rust/API.md, docs/rust/DESIGN.md (<n>)
YOU MAY EDIT: <paths>
YOU MUST NOT EDIT: everything else (especially docs/rust/API.md and redcast-proto)
INPUTS: <crates/files that already exist>
DELIVERABLES: <list, with file names>
ACCEPTANCE (all must pass): <commands + expected result>
RULES: (section 3 verbatim)
```

## 5. Packages

### P0 - contract (Coordinator, before any agent)

| ID | Deliverable | Acceptance |
|---|---|---|
| WP-0.1 | `rust/` workspace, `redcast-proto` (all types of `API.md`, JSON Schema export), `xtask ci`, `xtask check-api-map` | `cargo xtask ci` green; schema round-trip tests; every `self._app.<name>` of the GTK window is in API Appendix A (mapped or marked dropped) |
| WP-0.2 | `redcast-mock-engine`: serves state, applies `set`, animated synthetic preview, scripted failures (drop, busy, slow) | UI can run against it with no Python |
| WP-0.3 | Golden corpus generator (`tools/parity`), synthetic only | deterministic bytes; hash recorded |
| WP-0.4 | CI on GitHub Actions: Linux + Windows, fmt/clippy/test, schema drift check | green on a PR |

### P1 - Rust front over the Python engine

| ID | Package | Agent | Depends | Acceptance |
|---|---|---|---|---|
| WP-1.1 | `redcast-ui` shell: Theme global, main window layout, TopBar, tabs, Preview area, ActionBar | A | 0.1 | screenshot test of `main` matches `design/main.png` within tolerance; resizes 960x600..4K |
| WP-1.2 | Components: Dropdown (in-window popup, search, keyboard), Segmented, LabeledSlider, QuickTile, Banner, Dialog, Toast | B | 1.1 theme | every component has a `.slint` gallery page; keyboard test; popup stays inside window |
| WP-1.3 | `redcast-client`: WS client, reconnect/backoff, `EngineState` store with patches, optimistic set + revert, preview decoder (jpeg/bgra) to `slint::Image` | C | 0.1, 0.2 | tests against the mock engine: reconnect, patch ordering, slow-client drop, 30 fps preview at < 15 % of one core |
| WP-1.4a | **Spike, Coordinator only**: boot `NVBroadcastApp` without its window, keep the GLib main loop, marshal WebSocket calls onto it (`idle_add`), stream to the virtual camera. Touches the upstream core, so no implementer works on it blind | Coordinator | 0.1 |
| WP-1.4b | Python engine daemon: `api/` server implementing API v1 on top of the 1.4a runner, path->setter dispatcher from API Appendix B, JPEG preview, `engine.json` | D | 1.4a | contract tests replay the same scripts as the mock engine; all `set` paths map to existing `app.set_*` |
| WP-1.5 | Screens: Effects, Lens, Quality/Engine tabs wired to state | A | 1.1-1.3 | each control round-trips through the mock engine |
| WP-1.6 | Sources dialog + network-camera wizard + Prepare screen | B | 1.2, 1.3 | flows work against mock failure scripts |
| WP-1.7 | Settings, About (upstream credit), Audio tab, i18n en + pt-BR | Local | 1.5 | no untranslated key; About shows the doczeus notice |
| WP-1.8 | Real-hardware pass on CachyOS (KDE, Wayland and X11) and Windows at 100-200 % | Owner + Coordinator | 1.4, 1.5 | checklist in `docs/rust/design/ACCEPTANCE.md` all ticked, screenshots in `design/hidpi/` |

### P2 - Rust engine (each package replaces one Python module, behind the same API)

Briefs are written when P1 is done and the parity corpus exists. Order and gates are in
`ARCHITECTURE.md` sections 1 and 6. Spikes S1-S7 run first, one agent each, output is a short
report plus a throw-away prototype, not production code.

## 6. Acceptance by the coordinator (not by the agent)

1. Read the whole diff; reject anything outside the allowed paths.
2. Re-run the gates locally, do not trust pasted output.
3. Run the advisor on the diff for anything touching a contract, concurrency, or unsafe code.
4. Merge with a normal commit that records the agent, model and brief id.
5. If a package fails twice, the coordinator rewrites the brief or does the work itself.

## 7. Parallelism limits

At most 4 implementers at once (one per account) and never two on the same crate.
A package should be sized to finish within one 5-hour Gemini window; split otherwise.
