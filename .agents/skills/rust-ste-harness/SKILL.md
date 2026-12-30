---
name: rust-ste-harness
description: "Antigravity-native Rust (Edition 2024) verification harness and standalone analyzer architect powered by archgate v6, written in Simplified Technical English (STE). Supports (1) Clippy-style zero-dependency standalone archgate scan . --diff --no-cache --format text and (2) Full 5-layer IronClad Harness (archgate init 17-file bundle, boundaries.toml zone DAGs with optional crate-level allow_unsafe FFI/SIMD isolation, native 3-dialect archgate hook, .archgate/baseline.json ratchets, circuit-breaker sizing <= 800 prod LOC, anti-God-object and anti-over-slicing cohesion rules, archgate fast/verify/mutants/audit, optional Kani formal verification via just kani, hardened [workspace.lints]). Eliminates AI agent slop and maximizes human cognitive clarity. Use in Google Antigravity when bootstrapping, wiring standalone scan, auditing, rescuing, or hardening a Rust workspace."
---

# Rust STE + IronClad Deterministic Harness (`archgate` v6.3 Dual-Mode Edition)

Eliminate AI agent slop and slash code-review cost while maximizing human cognitive clarity. Run `archgate` either as a **Clippy-style zero-dependency standalone analyzer** (`archgate scan`) alongside standard Cargo tools, or as a **Full 5-Layer IronClad Harness** (`archgate init` + hooks + `fast`/`verify`/`audit`/`mutants` + optional `just kani`).

## Two Operating Modes (Pick the Right Fit)

| Mode | When to Use | Repo Footprint | Daily Command Cadence |
| :--- | :--- | :--- | :--- |
| **Mode A: Standalone Zero-Footprint (Clippy-Style)** | Existing repos with their own probe/CI scripts, or projects that must stay 100% independent of ArchGate | **Zero files** (no `.archgate/`, `boundaries.toml`, `justfile`, or `.agents/hooks.json`) | `cargo fmt` + `cargo clippy` + `cargo test` + `archgate scan . --diff --no-cache --format text` |
| **Mode B: Full 5-Layer IronClad Harness** | Greenfield or high-assurance workspaces wanting hard DAG/hook enforcement, receipts, and `.archgate/baseline.json` ratchets | 17-file `archgate init` bundle + hardened `[workspace.lints]` | `archgate fast` -> `archgate verify` -> `archgate audit --touched-only` -> `just merge-gate` (+ optional `just kani`) |

- **Strict Tool Separation in Standalone Mode:** `cargo fmt` owns formatting, `cargo clippy` owns lints, `cargo test` owns tests, and `archgate scan` runs pure architectural, cycle, `unsafe` isolation, and AST/audit signal analysis (`boundary` + `audit`) without redundantly wrapping `fmt`/`clippy`.

## Design Philosophy: Mechanical Floor, Deep Cohesive Modules, Low Review Cost

- **Hard Gates (`boundary`, `hook`, `fast`, `verify`, or `scan` boundary violations) enforce objective invariants only:** Unidirectional DAG boundaries, zero cyclic dependencies, crate-level `unsafe` isolation, formatting, `clippy::perf`, zero-panic/zero-stub, and protected config/test locks. Reviewers never waste time checking mechanical basics.
- **LOC is a Circuit Breaker, Never a Slicing Target:** Production `<= 800` LOC (`<= 1,100` total LOC with inline `#[cfg(test)]`) acts purely as an upper circuit breaker against runaway file growth—never a target that forces mechanical horizontal splitting (`_part2`, `_aux`, `_wave*`) or sibling cycles (`A <-> B`).
- **Audit Coordinates (`archgate audit` / `archgate scan` signals, non-blocking) expose God Objects & Over-Slicing:** Structural smells (`COH-001` write-state God structs, `COH-003` 1:1 pass-through wrappers, `helper_shattering`, `SHOTGUN-BOUNDARY`) emit pinpoint `file:line` coordinates so agents repair real structural defects without reward-hacking file splits.
- **Keep Safe Rust Clean, Isolate FFI/SIMD Cleanly:** Keep `unsafe_code = "deny"` on all normal business/domain crates (95%+ of the codebase), and isolate unavoidable FFI or benchmark-proven SIMD kernels in dedicated human-approved `allow_unsafe = true` Leaf crates (`*-sys`, `*-ffi`, `*-simd`) governed by strict `// SAFETY:` and single-op unsafe lints.

## When to Use

- Wiring a zero-dependency `archgate scan . --diff --no-cache --format text` self-repair loop into an existing Rust repository or probe script (Mode A).
- Bootstrapping a new Rust crate/workspace, rescuing an inherited Brownfield repo, or hardening an existing repo with the 17-file `archgate init` harness bundle (Mode B).
- Hardening `[workspace.lints]` / `[lints]` (`clippy::perf = "deny"`, zero-panic, zero-stub, `allow_attributes = "deny"`) and configuring isolated `allow_unsafe = true` FFI/SIMD crates.
- Enforcing native zero-subprocess runtime hooks (`archgate hook pre-edit|pre-cmd|post-audit|stop`), Brownfield `.archgate/baseline.json` one-way ratchets, optional Kani formal verification (`just kani`), and audit-only cohesion/shotgun/bloat/signal analysis (`archgate audit`).

## Antigravity Execution Protocol

### Mode A: Standalone Zero-Footprint Integration (Clippy-Style)

1. **Keep the Repo 100% ArchGate-Independent:** Do NOT run `archgate init`, and do NOT create `.archgate/`, `.agents/.state/`, `boundaries.toml`, `justfile`, or `.agents/hooks.json` in the target repo.
2. **Wire Optional Probe Step:** In the repo's existing verification script (see `references/antigravity-runtime.md` §7), run `archgate scan . --diff --no-cache --format text` ONLY when `archgate` is available on `PATH` (skip cleanly with `[SKIPPED]` when absent so external contributors/CI without ArchGate never break).
3. **Self-Repair Loop:** Run standard `cargo fmt`, `cargo clippy`, and `cargo test` alongside `archgate scan . --diff --no-cache --format text` (or `archgate scan . --no-cache --format text` for a full-repo sweep). Fix boundary violations and verified `file:line` audit signals before concluding.
4. **Verify Zero Footprint:** Confirm `.archgate/`, `.agents/.state/`, `boundaries.toml`, and `.agents/hooks.json` do not exist in the target repo after running `--no-cache`.

### Mode B: Full 5-Layer Harness Bootstrap

1. **Probe `archgate` First:** Check `archgate --version` in the terminal.
   - **Preferred (`archgate` installed):** Run `archgate init` (or `archgate init --check` to audit drift) to deploy the 17-file token-slim bundle directly. Then patch `Cargo.toml` with hardened `[workspace.lints]` / `[lints]` and explicit `[[test]] name = "integration" path = "tests/integration/main.rs"` from `references/harness-templates.md`, and customize `boundaries.toml` zones if needed.
   - **Fallback (`archgate` missing):** Read `references/harness-templates.md` and `references/antigravity-runtime.md` and write the workspace files directly. Explicitly report `DEGRADED (tool missing): archgate` and instruct the user to install it via `cargo install --path <archgate-repo> --locked`.
2. **Write Workspace Files Directly:** Never dump raw config templates in chat without writing them unless no workspace is open. Ensure `.gitignore` ignores `.archgate/` runtime artifacts (`ast_cache.json`, `last_fail.log`, `stop_state.json`, `verified_receipt.json`) and `.agents/.state/audit_log.jsonl`, while keeping committed policy files (`.archgate/baseline.json`, `.archgate/mutant_exceptions.toml`) trackable.
3. **Verify Immediately & Report Honestly:** Ensure every standard member crate `Cargo.toml` inherits `[lints]\nworkspace = true` (exception: human-approved FFI/SIMD isolation crates in `boundaries.toml` zones marked `allow_unsafe = true` must use the dedicated isolated safety `[lints]` table in `references/harness-templates.md` §2b). Run `archgate boundary --full` and `archgate fast --workspace` (or `just fast`). For Brownfield repos with pre-existing legacy debt, keep `.agents/hooks.json` disabled until the human freezes `.archgate/baseline.json` via `--write-baseline --unlock-config`. If any optional tool (`rust-analyzer`, `ast-grep`, `cargo-nextest`, `cargo-mutants`, `cargo-deny`, `cargo-modules`, `cargo-kani`) is missing, report `DEGRADED (tool missing)` or its `"skipped"` entry—never claim `PASS`.

## 5-Layer Harness Blueprint (Full Harness Reference)

### Layer 1: Physical Boundaries, Circuit-Breaker Modularity, Anti-God-Object Cohesion & FFI/SIMD Isolation

- **Toolchain Pinning (`rust-toolchain.toml`):** Pin stable Rust (`1.100.1` with `rustfmt` and `clippy`) so `-D warnings` never breaks unexpectedly on compiler upgrades.
- **Unidirectional Zone DAG (`boundaries.toml` + `archgate boundary`):**
  - Start with a single crate enforcing unidirectional `pub(crate)` zone boundaries (`allow_depends_on`, `allow_intra_zone = false`, `forbid_crates`, `allow_prelude_glob = true`, `receipt_extra_globs = ["templates/**"]`). Split into separate crates only when distinct compile/dependency boundaries (Sans-IO core vs heavy GPU/OS/HTTP adapters) genuinely justify it—never fragment a workspace into tiny 1–3 file pass-through crates or dump unrelated domains into a "God shared-types crate".
  - **Optional Crate-Level `allow_unsafe` FFI/SIMD Isolation:** Every zone defaults to `allow_unsafe = false`. When FFI or benchmark-proven SIMD requires `unsafe`, create a dedicated Leaf crate (`crates/*-sys`, `*-ffi`, `*-simd`) assigned to a crate-level zone with `allow_unsafe = true` in `boundaries.toml` (never single-module inside a safe crate).
  - **Circuit-Breaker File Sizing & Anti-Slicing / Anti-God-Object Rules (`Zero mod.rs`):**
    - **Production code (`#[cfg(test)]` excluded):** Circuit-breaker ceiling **`<= 800` prod LOC** (soft cohesion review around `550–650` prod LOC; honor stricter repo-local probe gates if already configured). Keep a single cohesive state machine, renderer pass, parser grammar, or exhaustive `match` router intact in one file so private fields remain `private` and readers can reason top-to-bottom without file-hopping.
    - **Total file (`#[cfg(test)]` included):** Ceiling **`<= 1,100` total LOC** (or `<= 800` total LOC in repos whose local static gate measures total file lines; move bulky scenario suites to `tests/` rather than slicing cohesive production code).
    - **Zero Over-Slicing & Zero Sibling Cycles:** Never split cohesive `< 500` prod LOC modules, never create arbitrary chunk files (`_part2`, `_aux`, `_ext`, `_ops`, `_wave*`, `_helpers`), and never split a module if doing so introduces sibling mutual imports (`A <-> B`) or widens internal fields to `pub(crate)`. When a module genuinely spans multiple vertical sub-responsibilities, decompose into Edition 2024 `pub(super)` child submodules (`src/<feature>.rs` + `src/<feature>/<sub_domain>.rs`, max depth 2, zero `mod.rs`) forming a strict parent -> child DAG.
    - **Zero God Objects & Zero Shallow Pass-Through Chains:** Partition structs with `10+` orthogonal fields or `30+` `&mut self` methods mixing independent lifecycles (`COH-001`) into focused sub-structs (`<= 7` cohesive fields) composed via narrow disjoint borrows. Ban `3+`-hop 1-line delegation chains and middle-man wrappers forwarding `>= 50%` of methods without a real invariant or crate boundary.
  - `archgate boundary` enforces `ARCH-001` (crate + component-level zone DAG, banned horizontal filenames `types/errors/traits/constants/utils/helpers/misc/manager/mod.rs`, prod `#[path = "..."] mod`, unlinked `.rs` ghost files, non-prelude glob imports, built-in `syn` Tier-1 Ironclad), `ARCH-002` (`petgraph` `tarjan_scc` cycles + optional `cargo-modules`), `ARCH-UNSAFE-001` (`unsafe` confined strictly to `allow_unsafe = true` crates with mandatory safety lints), and `DDD-001` (`domain_model` `pub` field leak).
- **Supply-Chain Gate (`deny.toml`):** Apply the modern `cargo-deny` schema and run `archgate deny` (`cargo deny check`).

### Layer 2: Hardened Edition 2024 Static Lints & Formatting

Apply `[workspace.lints]` (or `[lints]`), `clippy.toml`, and `rustfmt.toml` from `references/harness-templates.md`:

- **Rustc Soundness & Visibility (`[workspace.lints.rust]`):**
  - `unsafe_code = "deny"`, `unsafe_op_in_unsafe_fn = "deny"`, `unused_must_use = "deny"`, `unfulfilled_lint_expectations = "deny"`, `unreachable_pub = "deny"`, `let_underscore_drop = "deny"`, `missing_debug_implementations = "warn"`, and `unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }` (so `#[cfg(kani)]` proof modules compile cleanly under `-D warnings`).
  - Isolated `allow_unsafe = true` FFI/SIMD crates override only `unsafe_code = "allow"` while hard-denying `unsafe_op_in_unsafe_fn`, `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block`, `missing_safety_doc`, `cast_ptr_alignment`, `ptr_as_ptr`, `allow_attributes`, and all zero-panic/anti-stub lints.
- **Performance, Zero-Panic, Anti-Stub & Anti-Error-Swallowing (`[workspace.lints.clippy]`):**
  - `perf = { level = "deny", priority = -1 }` and `pedantic = { level = "warn", priority = -1 }` (`module_name_repetitions`, `missing_errors_doc`, `missing_panics_doc` allowed to prevent doc-slop).
  - Hard-deny panic/stub vectors: `unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`, `unreachable`, `unwrap_in_result`, `panic_in_result_fn`, `get_unwrap`, `indexing_slicing`.
  - Hard-deny silent error drops: `let_underscore_must_use`, `let_underscore_future`, `unused_result_ok`, `map_err_ignore`.
  - Hard-deny lint bypasses and decoy test blocks: `allow_attributes = "deny"`, `allow_attributes_without_reason = "deny"`, `items_after_test_module = "deny"`. Only narrow-scoped individual `pedantic` `#[expect(clippy::..., reason = "...")]` is permitted (e.g., `too_many_lines` on a flat exhaustive `match` table).
  - Hard-deny concurrency/unsafe/cohesion/output hazards: `await_holding_lock`, `await_holding_refcell_ref`, `rc_mutex`, `mem_forget`, `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block`, `wildcard_imports`, `wildcard_enum_match_arm`, `dbg_macro`, `print_stdout`, `print_stderr`, `disallowed_methods`, `disallowed_types`; enable `cognitive_complexity = "warn"` (`threshold = 20`).
- **Mechanical API Bans & Anti-Micro-Slicing Thresholds (`clippy.toml`):**
  - `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-indexing-slicing-in-tests = true`, `allow-panic-in-tests = true`, `allow-dbg-in-tests = false`.
  - `cognitive-complexity-threshold = 20`, `too-many-lines-threshold = 120` (relaxed from 15/80 so flat `match` dispatchers and linear state transitions are never artificially shattered into micro-helpers), `too-many-arguments-threshold = 6`, `max-fn-params-bools = 1`, `max-struct-bools = 2`.
  - Ban `std::dbg` via `disallowed-macros`, and ban `std::process::exit`, `std::mem::forget`, `tokio::sync::mpsc::unbounded_channel`, `std::sync::mpsc::channel`, `std::time::SystemTime::now`, `std::thread::sleep`, `std::env::set_var`, `std::env::remove_var` via `disallowed-methods`.

### Layer 3: Native `archgate hook`, AST Rules & Blast-Radius Control

- **Token-Slim Passive & Runtime Guardrails (`references/antigravity-runtime.md`):**
  - `AGENTS.md` (`<= 25` lines, no YAML frontmatter) + `.agents/rules/rust-invariants.md` (`<= 15` lines, `trigger: glob`, `globs: "*.rs, Cargo.toml"`).
  - `.agents/hooks.json`: Calls native `archgate hook pre-edit|pre-cmd|post-audit|stop` directly (zero Python scripts, zero subprocesses on `pre-edit`/`pre-cmd`/`post-audit`).
  - **Mechanical Protections:**
    - `pre-edit`: Fail-Closed payload reconstruction, Path Jail canonical relative key, `head_oid`-matched Write-Once `scope_contract.json` (no globs), 5-file blast radius via `audit_log.jsonl`, `SCOPE-003` protected config + `Cargo.toml` structural lock, Brownfield Grandfathering via `.archgate/baseline.json`, and normalized Append-Only test lock (`SCOPE-002`).
    - `pre-cmd`: 3-dialect (`Posix`, `PowerShell`, `CmdLiteral`) fail-closed shell scanner blocking agent `git commit/reset/rebase/merge`, `eval`/`$(...)`/heredocs, `RUSTFLAGS`/`CARGO_*RUSTFLAGS`/`CLIPPY_CONF_DIR` overrides, `--skip`/`--exclude`, privileged `archgate` flags, and protected-file shell pivots.
    - `stop`: Composes `boundary --diff` + `.archgate/verified_receipt.json` (`tree_sha256`) + 3-retry circuit breaker (`.archgate/stop_state.json`).
  - `.agents/agents/rust-ste-reviewer/agent.md`: Cold Source-Only read-only Evaluator subagent (`subagent: true`, `mainAgent: false`) auditing `git diff` and raw source code directly—never executes `archgate`/`clippy`/`test` and never inspects harness receipts/logs (`verified_receipt.json`, `scope_contract.json`, `audit_log.jsonl`, `baseline.json`) to prevent tool-anchoring bias (aligned with `/rust-ste-reviewer`).

### Layer 4: Behavior, Negative Compilation & Diff-Scoped Mutation Gate

- **Single Integration Test Binary:** Consolidate integration tests under `tests/integration/main.rs` (`#![cfg(test)]` on line 1) AND declare `[[test]] name = "integration" path = "tests/integration/main.rs"` in `Cargo.toml`.
- **Scoped 1-Shot Verify (`archgate verify`):** Runs `archgate fast` -> `nextest` (falls back to `cargo test -q` with explicit `skipped` notice) across `dirty_pkgs` + transitive workspace reverse dependencies -> `cargo test --doc` -> `cargo doc --no-deps --message-format=json` (`-D warnings`). Writes `.archgate/verified_receipt.json` on pass and emits `OK\n` (3 bytes).
- **Diff-Scoped Mutation Gate (`archgate mutants`):** Builds an unpolluted `a/`·`b/` diff using a temporary `GIT_INDEX_FILE`, fails closed if `cargo mutants --list` fails, respects `.archgate/mutant_exceptions.toml`, and classifies `MUT-001`/`MUT-002`/`MUT-003`.

### Layer 5: Performance, Soundness, Formal Proofs & Audit-Only Analysis

- **Performance, Memory Soundness & Formal Verification (Kani):** Enforce `clippy::perf = "deny"`, pointer-width-guarded layout assertions, Criterion benchmarks (`benches/`), Miri (for pure-Rust `unsafe` in isolated crates), **Kani (`just kani` / `#[cfg(kani)]` `#[kani::proof]`)** for bit-precise bounded model checking of arithmetic bounds, panic freedom, and `unsafe` invariants in isolated `allow_unsafe = true` FFI/SIMD crates or critical parsers/state machines (require explicit `#[kani::unwind(N)]` on loops and audit every `kani::assume(...)` against production guards; note that foreign C FFI bodies require Rust-side stubs/models), and `loom` / `tracing-mutex` (for multi-lock ordering).
- **Audit-Only Structural & Risk Diagnostics (`archgate audit` / `archgate scan`):** Strictly isolated from daily blocking gates to prevent reward-hacking fragmentation. Reports:
  - `cohesion`: `COH-001` write-state partitions (God-struct detector), `COH-002` SCIP cut-weight-0 islands, `COH-003` SCIP prod 1:1 `sole_consumer` (shallow wrapper detector; exempts parent-child component submodules and cross-zone entrypoint delegation), `COH-004` scattered `#[cfg(feature)]`.
  - `shotgun`: `SHOTGUN-HIDDEN`/`BOUNDARY`, `CHURN-HUB` with HEAD `git log -L --no-patch` `hot_fns`.
  - `hygiene`: `file_bloat` (circuit-breaker LOC), `helper_shattering` (micro-slicing detector), `visibility_leak` (`pub(crate)` leaks caused by bad splits), `single_consumer_shared`, `allow_debt`, `HYG-TEST-ONLY-IMPORT-001`, `HYG-DEAD-UNDERSCORE-USE-001`, `HYG-UNUSED-PRIV-PARAM-001`, `HYG-HARNESS-ORPHAN-001`.
  - `signals`: `PERF-LOOP-001`, `ASYNC-SELECT-001`, `SIG-CALL-TRIANGLE-001`, `SIG-CQS-EFFECT-001`, `SIG-CMD-SWALLOW-001`, `SIG-POST-TRUNCATE-001`, `SIG-SECURITY-LEXER-MATRIX-001`, `SIG-UNSAFE-SURFACE-001`.

## Execution Cadence

- **Standalone Mode (Zero-Footprint):**
  1. Run standard Cargo checks (`cargo fmt --all -- --check`, `cargo clippy`, `cargo test` or the repo's existing probe script).
  2. Run `archgate scan . --diff --no-cache --format text` (or `archgate scan . --no-cache --format text` for full repo) and repair reported boundary violations, cycles, God-struct partitions, and over-slicing signals.
- **Full Harness Mode (`justfile` -> `archgate`):**
  1. **`just fast` (`archgate fast`) — after every edit:** `boundary` + `fmt` + dirty-pkg `clippy --all-targets --message-format=json -- -D warnings` + optional `ast-grep`. Pass -> `OK\n`.
  2. **`just verify` (`archgate verify`) — on feature completion:** `fast` + dirty+rdeps `nextest`/`test` + `--doc` + `cargo doc` JSON + `.archgate/verified_receipt.json`. Pass -> `OK\n`.
  3. **`just audit` (`archgate audit`) — before review / PR:** Touched-only (`--touched-only` default, `--diff-baseline` if baseline exists) or full-repo (`--full-repo`) single-line Minified JSON.
  4. **`just merge-gate` — before PR merge:** `archgate verify --workspace` + `archgate deny` + `archgate mutants` + `archgate audit --touched-only` + `cargo bench --workspace --no-run`.
  5. **`just kani` (`cargo kani --workspace --output-format=terse`) — optional formal verification:** Run bounded model checking on `#[cfg(kani)]` `#[kani::proof]` harnesses (or `just kani-harness <name>` for a single exact harness) for isolated `allow_unsafe = true` crates and critical arithmetic/invariant proofs. Report `DEGRADED (tool missing): kani` if `cargo-kani` is not installed; keep out of daily `fast`/`verify`.
