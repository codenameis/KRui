---
name: rust-ste-builder
description: "Antigravity-exclusive closed-loop Rust (2021/2024 Edition) development skill integrated with archgate v6, written in Simplified Technical English (STE). Eliminates AI agent slop and maximizes human cognitive clarity via deep cohesive modules (<= 800 prod LOC circuit breaker), anti-God-object disjoint state partitioning, zero mechanical over-slicing or pass-through wrapper chains, newspaper top-down file layout, idiomatic slice/iterator patterns, partial-failure atomicity, and 2-tier SIMD/FFI isolation. Supports both Full Harness (archgate fast/verify) and zero-footprint standalone mode (cargo fmt/clippy/test + archgate scan . --diff --no-cache --format text) with zero chat code dumps. Use in Google Antigravity when authoring, refactoring, rescuing, or optimizing Rust code."
---

# Rust STE Builder (`archgate` v6.3 Cognitive-Cohesion Edition)

Author deep, cohesive, human-readable, high-performance Rust directly in the Google Antigravity workspace with zero AI agent slop. Skip LLM self-review prose; enforce invariants through deep vertical modules, orthogonal state partitioning (zero God objects), zero mechanical over-slicing, top-down cognitive flow, and deterministic terminal verification in either **Full Harness Mode** or **Standalone Zero-Footprint Mode**.

## When to Use

- Authoring new Rust crates, features, domain engines, adapters, or FFI/SIMD hot kernels in Antigravity.
- Refactoring God objects, cyclic subsystems, over-sliced sibling files (`_part2`, `_wave*`, `_aux`), shallow pass-through wrapper chains, `.clone()` surrender, or micro-helper soup into clean, deep modules.
- Executing approved Brownfield rescue milestones under `.archgate/baseline.json` ratchets or running zero-footprint self-repair loops on standalone repos.
- Optimizing verified hot paths while keeping general control paths clean, linear, and effortless to read.

## Antigravity Closed Execution Loop (Mandatory)

1. **Detect Repo Mode & Blast-Radius Pre-Check:** Inspect `Cargo.toml`, affected modules, and whether `boundaries.toml` or `.agents/hooks.json` exists.
   - Adding one feature, rule, or variant should touch `<= 2` files (one cohesive vertical module + at most one parent registration line).
   - **Full Harness Mode** (`boundaries.toml` or `.agents/hooks.json` present): If a task requires touching `> 5` files, write a Write-Once `.agents/.state/scope_contract.json` whose `head_oid` matches the exact current Git `HEAD` (zero `*`/`**` globs) BEFORE editing the 6th file.
   - **Standalone Zero-Footprint Mode** (neither `boundaries.toml` nor `.agents/hooks.json` present): Do NOT create `.archgate/`, `.agents/.state/`, `boundaries.toml`, `justfile`, or `.agents/hooks.json` in the repository.
2. **Direct Workspace Edits Only:** Create and edit files directly in the Antigravity workspace. Never dump full source files with `// File: <path>` headers into chat unless no workspace exists.
3. **Mandatory Deterministic Terminal Gate (Mode-Aware):**
   - **Mode A — Full Harness Repo:**
     - After every edit batch: run `archgate fast` (3-byte `OK\n` on pass; inspect `.archgate/last_fail.log` on failure).
     - On feature/milestone completion: run `archgate verify` (issues `.archgate/verified_receipt.json` required by `archgate hook stop`) and `archgate audit --touched-only` (add `--diff-baseline` when `.archgate/baseline.json` exists).
   - **Mode B — Standalone Zero-Footprint Repo (Clippy-Style):**
     - Run the repository's standard verification chain (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test` or the repo's existing probe script).
     - Alongside those Cargo checks, run `archgate scan . --diff --no-cache --format text` (pure `boundary` + `audit` analysis; writes zero files to the repo). Self-repair every reported `file:line` boundary violation, cycle, and genuine cohesion signal before completing.
   - **Fallback (`archgate` missing on `PATH`):** Run the repo's probe script or `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo test --doc --workspace` and explicitly report `DEGRADED (tool missing): archgate`. Never hide missing tools or finish a turn with unverified edits.
4. **Honest Fixes & Append-Only Tests:** Resolve compiler, Clippy, and `archgate` failures at the structural root. Never weaken `Cargo.toml`/`clippy.toml`/`boundaries.toml`, never use `#[allow(...)]` or `#![expect(...)]`, and never attach `#[expect]` to Tier-1 deny lints (`unwrap_used`, `perf`, `todo`, etc.). Use narrow `#[expect(clippy::..., reason = "...")]` solely for genuine `pedantic` false positives (such as `too_many_lines` on a flat exhaustive `match` table). Respect the Append-Only test lock (`SCOPE-002`): never weaken/delete/ignore existing assertions; add new tests with real runtime assertions.
5. **Concise Diff Report:** Report only touched files (with prod/total LOC), key invariant/cohesion decisions, and passing gate outputs. Never run `git commit`/`reset` as an agent, and never emit self-review essays.

## Conflict Tie-Breaker

When two rules pull in opposite directions, apply this strict priority order:

1. **Soundness & Survivability:** Zero UB, panics, deadlocks, silent error drops, partial state corruption, or fake/stub implementations.
2. **Deep Cohesion, Anti-God-Object & Blast-Radius Isolation:** Narrow public interfaces hiding rich cohesive logic, disjoint sub-state structs, and strict unidirectional DAG boundaries (zero cyclic imports, zero shotgun surgery).
3. **Human Cognitive Clarity & Linear Flow:** Newspaper top-down file layout, linear 20–80 line functions (up to 120 lines for flat `match` routers), clean slice/iterator patterns, and private encapsulation (never sacrifice private fields or linear readability just to shave line counts).
4. **YAGNI & Zero Pass-Through Bloat:** Zero speculative traits, `3+`-hop forwarding chains, mechanical `_part2` file slicing, or 1:1 mirror DTO boilerplate.

## Axis 1: Deep Modules, Circuit-Breaker Sizing, Anti-God-Object & Anti-Over-Slicing

- **Deep Modules Over Shallow Wrappers (Ousterhout Principle):** Design modules and structs with a **small, obvious public API** encapsulating rich internal logic. Ban shallow middle-man structs/modules that forward `>= 50%` of their methods in 1 line without adding a domain invariant, capability restriction (`#[repr(transparent)]` read-only newtype), crate-level DIP, or Rust Orphan-Rule trait adapter. When an Orphan-Rule newtype is required, expose `as_inner()` / `inner_mut()` rather than duplicating 10+ forwarding methods or 1:1 mirror Config DTOs. Never build `3+`-hop 1-line pass-through delegation chains.
- **Anti-God-Object State Partitioning (Zero Omnibus Structs & Crates):**
  - Never create a **God Struct** (`10+` orthogonal fields or `30+` `&mut self` methods mixing independent lifecycles such as persistent topology + transient IME/focus + async I/O + render caches). Group fields that mutate together into focused domain sub-structs (`<= 7` cohesive fields) and pass narrow disjoint borrows (`&self.topology, &mut self.focus`) to domain functions.
  - Never dump unrelated domain models into a "God shared-types crate" (e.g., mixing GPU display lists, text automata, and reactive signals in one crate). Extract focused, minimal-dependency contract crates along true consumer boundaries, and keep sibling subsystems in a strict **unidirectional DAG** (`lower_model <- middle_domain <- upper_orchestrator`).
- **Circuit-Breaker File Sizing (`<= 800` Prod LOC) & Zero Mechanical Slicing:**
  - **Production Code (`#[cfg(test)]` excluded): Circuit-breaker ceiling `<= 800` LOC** (soft cohesion check around `550–650` LOC; honor stricter repo-local static gates such as `<= 800` total file LOC if present). Keep a single cohesive state machine, renderer pass, parser grammar, or exhaustive `match` router together in one file so internal fields remain `private` and a human can read the entire mechanism without tab-hopping.
  - **Total File Length (`#[cfg(test)]` included): Ceiling `<= 1,100` LOC** (or `<= 800` total LOC in repos whose local static gate measures total file lines; move large multi-component scenario suites to `tests/` rather than slicing cohesive production code).
  - **Ban Mechanical Over-Slicing & Sibling Cycles:** Never split cohesive `< 500` prod LOC modules. Ban horizontal taxonomy files (`types.rs`, `errors.rs`, `traits.rs`, `constants.rs`, `utils.rs`, `helpers.rs`, `misc.rs`, `manager.rs`, legacy `mod.rs`), arbitrary chunk suffixes (`_part2`, `_aux`, `_ext`, `_ops`, `_wave*`, `_impl`), and prod `#[path = "..."] mod`.
  - **Cohesive Merge Rule:** If splitting a module forces two sibling files to import each other (`A <-> B` ping-pong) or forces private struct internals to widen to `pub(crate)`, the split is broken—**merge them back** into one cohesive module (or extract a pure leaf value module at the bottom of a strict parent -> child `pub(super)` hierarchy, max depth 2).
- **Single-Point Dispatch Rule (No Parallel `match` Chains):** Match an extensible domain `enum` in at most one routing site (or inside `impl TheEnum`).
- **Sans-IO Core:** Keep core domain crates synchronous, deterministic, and pure in-memory over values and slices (zero `tokio`, HTTP, DB, `std::fs`, wall-clock, `std::env`, or global OS thread pools). Inject assets, fonts, clocks, and config explicitly from outer host shells.
- **Visibility & Trait Restraint:** Default all items to `private`; prefer `pub(super)` inside parent-child trees, narrow `pub(crate)` across crate subsystems, and minimal `pub` surfaces externally (`pub use` clean facades rather than exposing dozens of raw `pub mod` internals). Avoid mutually exclusive Cargo features that switch public type aliases; preserve Cargo feature additivity.

## Axis 2: Boundary Type Design, CQS & Actionable Errors

- **Parse at Boundaries, Trust Inside Core:** Validate raw external inputs once at ingress into private-field newtypes (`#[repr(transparent)]`) via `TryFrom` or smart constructors (`NonZero*`; never derive `Default` on invariant types).
- **Eliminate Impossible States & Boolean Traps:** Collapse coupled parallel `Option`/`bool` fields into a data-carrying `enum`. Replace ambiguous call-site `bool` flags and anonymous tuple parameters with domain-named enums/structs.
- **Earned Typestate & Strict CQS:** Never hide disk/network/state writes inside `check_*`, `validate_*`, `is_*`, `has_*`, or `compute_*` functions (`SIG-CQS-EFFECT-001`), and avoid unconditional call triangles (`A -> H` and `A -> B -> H`) executing side effects twice (`SIG-CALL-TRIANGLE-001`).
- **Zero Silent Failure & Truthful Verdicts:** Never swallow subprocess or I/O failures via `.status.success().then(...)`, `eprintln!`, or `return Ok(None)` (`SIG-CMD-SWALLOW-001`), and never truncate evaluated result vectors before checking failures (`SIG-POST-TRUNCATE-001`).
- **Exhaustive Matching & Workspace `#[non_exhaustive]` Ban:** Match internal enums exhaustively without `_ =>`. Reserve `#[non_exhaustive]` strictly for externally published SemVer crates.
- **Caller-Centric Error Hierarchy & Checked Math:** Define flat `thiserror` error enums preserving causal chains via `#[source]` / `#[from]`. Restrict `anyhow`/`eyre` to binary entrypoints. Use `checked_*` or `saturating_*` arithmetic for capacities, offsets, sizes, and counts. Zero `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, or `unreachable!()` in production paths.

## Axis 3: Ownership, Borrow Splitting, Atomicity & Concurrency

- **Disjoint Borrow Splitting Over `.clone()` Surrender (`COH-001`):** Pass narrow sub-struct borrows (`&self.catalog, &mut self.ledger`) to domain steps instead of `&mut self` God-borrows or defensive `.clone()` workarounds. Do NOT strip invariant-enforcing methods off domain entities just to expose raw `HashMap`/bitflag fields across 100+ files; encapsulate invariants on the owning sub-struct itself.
- **Caller-Controlled Allocation & Thin Generic Wrappers:** Accept `&str` and `&[T]` for read views; take owned `String`/`Vec<T>` only when storing unconditionally; use `Cow<'_, str>` for conditional mutation; write `Arc::clone(&h)` explicitly; keep `impl AsRef<Path>` outer wrappers to 1–3 lines delegating to a concrete `fn inner(path: &Path)`.
- **Partial-Failure State Atomicity:** Compute and validate all fallible work (`?` / `.await`) in local staging values (or an RAII `Drop` rollback guard disarmed on `.commit()`) BEFORE mutating `self`. Pair fallible `&mut self` mutations with a unit test asserting state invariance on `Err`.
- **Infallible `Drop` & No `Deref` Polymorphism Abuse:** Keep `Drop`, `Default`, `Deref`, and `From`/`Into` free of blocking I/O, locks, thread spawns, and panics.
- **Cancellation-Safe Concurrency:**
  - Use `+ use<'a, T>` precise capturing on `-> impl Trait` returns (Rust 1.82+ / Edition 2024) when needed to avoid over-capturing borrows.
  - Enforce one canonical lock order across multi-lock paths; drop all lock/borrow guards before `.await`.
  - Inside `loop { tokio::select! { ... } }`, poll only cancel-safe futures before `=>` (`ASYNC-SELECT-001`).
  - Bound every channel, queue, cache, and `JoinSet`. Never call `std::env::set_var` or `SystemTime::now()` for elapsed durations.

## Axis 4: Human Cognitive Clarity, Zero Agent Slop & Two-Tier SIMD/FFI Performance

- **Newspaper Top-Down Module Layout (Instant Comprehension):** Organize every `.rs` file so a reader grasps its purpose in 10 seconds:
  1. Module-level `//!` invariant summary (1–3 lines, only when non-obvious) + public types and public entrypoints at the **top** of the file.
  2. Core state transitions and primary execution steps in top-to-bottom call order.
  3. Private pure helpers below their callers.
  4. `#[cfg(test)] mod tests` at the very bottom.
- **Linear Control Flow (Zero `helper_shattering`):** Write cohesive `20–80` line functions (up to `120` lines for flat exhaustive `match` dispatchers; `cognitive_complexity <= 20`, nesting `<= 3` levels via `let ... else` and `?`). Extract a helper ONLY when it (a) is reused `2+` times, (b) isolates an independent domain step with a clean `Input -> Output` signature, or (c) enables disjoint field borrow-splitting. Never shatter one linear sequence into `3+` single-use `<= 6`-line micro-helpers that force the reader to scroll up and down repeatedly.
- **Idiomatic Panic-Free Patterns Over Defensive Clutter:** Use destructuring slice patterns (`let [first, rest @ ..] = s else { ... };`), `.split_first()`, `.iter()`, `.enumerate()`, `.windows(N)`, `.chunks_exact(N)`, and `.zip()` instead of C-style `for i in 0..len` + `.get(i).ok_or(...)?` clutter. Cap iterator chains at `<= 4` clear stages; never use `.remove(0)` / `.insert(0, ..)` inside loops (`PERF-LOOP-001`).
- **Zero Slop Comments & Dead Debris:** Never write narrating comments (`// Loop over items`) or empty doc boilerplate (`/// Creates Foo`). Write ONLY concise `// [Domain Why]:`, `// [Perf Why]:`, or `// SAFETY:` comments for non-obvious invariants. Leave zero dead imports or unused `_param` arguments.
- **Two-Tier SIMD / FFI Performance Isolation:**
  1. **Tier 1 (Default — 95%+ Safe Rust):** Use zero-cost safe Rust (`Vec::with_capacity`, `Box<[T]>`, static dispatch, SoA/arena indices) and LLVM auto-vectorization (`chunks_exact(N)`, `zip`, fixed arrays) first.
  2. **Tier 2 (Isolated FFI / Proven SIMD Hot Kernels Only):** Isolate unavoidable `unsafe` strictly inside a dedicated human-approved Leaf crate (`crates/*-sys`, `*-ffi`, `*-simd`) marked `allow_unsafe = true` in `boundaries.toml`, with 1 `unsafe` op per block, runtime CPU feature guards, concrete `// SAFETY:` proofs, and Miri verification.

## Axis 5: Pragmatic Constants, Anti-Fake-Perf & Test Integrity

- **Sane Symbolic Constants:** Allow self-evident math literals (`0`, `1`, `2`, `10`, `100`, `0.5`) in context and literals in tests; ban noise constants (`const ONE: usize = 1;`) and unexplained magic capacities/timeouts/tolerances (use unit-suffixed `const` or typed `Config`).
- **Domain Anti-Fake-Perf:** Demand-driven GUI VSync rendering (zero `1..=50ms` `sleep`/`interval` polling loops); `spawn_blocking` for sync I/O or heavy CPU in async servers; zero coarse `Mutex` or per-chunk `Vec` allocs inside parallel/SIMD loops; deterministic `BTreeMap`/`BTreeSet` when output order matters.
- **Honest Verification & Metamorphic Security Matrices:** Assert exact postconditions, error-path rollback invariance, 2-call cache-hit metrics, `proptest` invariants, and metamorphic security matrices—never write tautological or `.is_ok()`-only smoke tests.
