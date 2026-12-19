# TUI 与映射模型优化 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the approved five-part improvement in `docs/superpowers/specs/2026-12-19-tui-and-mapping-improvements-design.md`.

**Architecture:** Keep the existing `AgentConfig { mapped_models, roles }` storage and derive Claude's exposed list from fixed role slots. Replace the inline select dropdown with a dedicated nested modal chooser backed by chooser state in `Ui`. Expose parsed request JSON to Rhai only when a request script exists. Brighten dark-theme text tokens. Add `opcworker` to the user's SQLite config.

**Tech Stack:** Rust 2024, nsh 0.5 TUI, Rhai 1.27, serde_json, SQLite.

**Spec:** `docs/superpowers/specs/2026-12-19-tui-and-mapping-improvements-design.md`

## Global Constraints

- No configuration schema migration; existing databases must load unchanged.
- No protocol translation and no change to failover order/circuit semantics.
- Only parse/convert request JSON when `request_script` is configured for the mapped model.
- Do not commit unless the user asks (repo has pre-existing WIP changes).

## Review Focus

- Chooser popup keys must not commit or close the underlying form (Enter/Esc/Tab while open).
- After closing the chooser the form's focused select must regain keyboard focus.
- Filtering must handle 0 matches without panicking or confirming a stale option.
- Claude commit with all slots unmapped must be valid (no dangling role references).
- Request scripts must still work when the request body has no JSON/`request` is absent.

---

### Task 1: Dark theme contrast

**Files:** Modify `crates/mix-tui/src/theme.rs`, `crates/mix-tui/src/components.rs`

- [ ] Raise dark `muted-foreground` to ~`oklch(0.90 0.005 260)`, light to ~`oklch(0.36 0.01 250)`, brighten dark `destructive` to `oklch(0.76 0.15 22)`; make `Tone::Muted` badge use a brighter text (`foreground`) on `muted`.
- [ ] Verify existing render tests still draw expected labels.

### Task 2: Request script JSON variable

**Files:** Modify `crates/mix-core/src/script.rs`, `crates/mix-server/src/forward.rs`, `crates/mix-tui/src/pages/modals.rs`; Test: `crates/mix-core/src/script.rs` tests, `crates/mix-server/tests/forward.rs`.

**Interfaces:** `ScriptInput<'a>` gains `pub json: Option<&'a serde_json::Value>`; request scripts get Rhai constant `request` converted from `input.json` (unit when absent); response scripts are unchanged.

- [ ] Add unit test `request_script_reads_parsed_json_fields` (asserts `request["max_tokens"] == 8000`, nested and array access); add server integration test `request_script_matches_json_field_and_fails_over` (first target skipped, second hit).
- [ ] In `forward.rs`, call `should_transfer_request` only when `scripts.has_request_script(&ctx.external_model)`, passing `json: Some(&body)`; set `json: None` on response inputs.
- [ ] Update model editor placeholder to mention `request["字段"]`.
- [ ] Run `cargo test -p mix-core script::` and `cargo test -p mix-server --test forward request_script`.

### Task 3: Standalone select chooser popup

**Files:** Modify `crates/mix-tui/src/kit.rs`, `crates/mix-tui/src/app.rs`, `crates/mix-tui/src/pages/modals.rs`, `crates/mix-tui/src/app.rs` (`Ui`); Test: `crates/mix-tui/tests/render.rs`.

**Interfaces:** `kit::ChooserState { label, options, field, target, filter, highlight }`; `Ui.chooser: Signal<Option<ChooserState>>`; functions `kit::open_chooser(&Rc<Ui>, usize)`, `kit::chooser_move`, `kit::chooser_confirm`, `kit::chooser_cancel`, `kit::chooser_jump`; `modals::enter_focused`.

- [ ] Remove inline menu from `kit::selector`; render fixed single-line box only; focus styling only changes border; clicking opens chooser.
- [ ] Add chooser modal (separate `modal()` layer over form): title `选择 · {label}`, auto-focused filter input, `N / total 项` count, windowed 7-row list with highlight, Enter confirm, Esc cancel, ↑↓ navigate, click select.
- [ ] Route keys: Enter opens chooser on Select (or confirms inside chooser), Esc closes chooser first, ↑↓ moves chooser highlight when open else form focus, Space opens chooser on Select, ←/→ still cycles when closed, Tab ignored while chooser open; `modals::move_focus` no longer cycles Select; `cycle_choice` no-ops while chooser open; filter input handles typed characters.
- [ ] Restore form focus after chooser closes via `field` effect reading `chooser`.
- [ ] Update/add render tests: chooser opens on Enter, filters options, Enter selects and closes, Esc returns to form without changing value, switching fields does not move layout; update old inline-expansion test expectations for left/right cycling.
- [ ] Run `cargo test -p mix-tui --test render`.

### Task 4: Claude fixed role slots & unnamed harness models

**Files:** Modify `crates/mix-tui/src/pages/modals.rs`, `crates/mix-tui/src/pages/agents.rs`, `crates/mix-tui/src/pages/mod.rs`; Test: `crates/mix-tui/tests/render.rs` (and `cargo test -p mix-core`).

**Interfaces:** `agents::has_named_roles(kind) -> bool` (true when registry roles contain anything other than `default`).

- [ ] `edit_agent`: named-role harnesses render status select + fixed role selects in registry order (default displayed as `默认（无名）`, others `{role} 角色`), options `[不映射, ...mapped_models]`; no expose toggles. Other harnesses render status select + expose toggles only.
- [ ] `commit_agent`: for named roles build `roles` from role fields and derive `mapped_models` as unique referenced models in config order; for others build `mapped_models` from toggles and keep/derive `roles.default` only when kind has a default role.
- [ ] `toggle_selected` auto-fill for empty profiles: named-role harness → default slot = first mapped model; others keep all mapped models.
- [ ] `agents::detail_panel`: named-role harness shows role slots; others show exposed models only.
- [ ] Tests: Claude editor shows fixed role labels and no expose toggle; selecting a mapped model for a role via chooser then saving updates draft without invalid validation; existing agent tests pass.
- [ ] Run targeted render tests.

### Task 5: Add `opcworker` mapped model + docs

**Files:** SQLite config `~/.local/share/mix-llm-proxy/mix-llm-proxy.db`; `README.md` (script docs).

- [ ] Append `[[mapped_models.opcworker.targets]]` for opendesign → r4 → opencode → commandcode (exact `deepseek-v4.1-flash` / `deepseek/deepseek-v4.1-flash`), verify parse via python tomllib, backup DB, update `settings.config`, verify with sqlite3.
- [ ] Document `response_script` 400+message and request script `request["field"]` usage in README scripts section.
- [ ] Remind the user to restart the running TUI so it loads the updated DB config.
