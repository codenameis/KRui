---
name: rust-ufe
description: "Universal-First Engineering (UFE) for Rust (2021/2024 Edition) in Google Antigravity: enforces prior-art and battle-tested crate discovery, empirical CLI/FFI/wire interface measurement, zero hardcoding via algebraic and type-level domain closure, deep cohesive modules (zero God objects, zero mechanical over-slicing, high cognitive clarity), hardest-first core development with zero temporary or staged code, invariant-preserving failure symmetry, lean counterexample falsification, and mandatory second-pass verification. Load whenever writing, modifying, refactoring, debugging, or reviewing Rust code, Cargo workspaces, or crates. Do not use for C#, Python, JS/TS, or non-Rust tasks."
---

# Rust UFE (Universal-First Engineering for Rust)

Apply mathematical rigor, structural universality, and high cognitive clarity to every piece of Rust code (`*.rs`, `Cargo.toml`, crates, and workspaces) you write, modify, debug, or review. Never trade long-term architectural health for short-term closure, and take the full exploration and reasoning depth needed to uncover the true underlying structure.

## When to Use

- Writing, modifying, refactoring, or optimizing Rust crates, domain engines, parsers, solvers, state machines, async services, or FFI/SIMD kernels.
- Debugging Rust defects at their structural and type-theoretic root instead of adding ad-hoc boundary patches.
- Auditing or reviewing Rust diffs and workspaces for hardcoding, God objects, mechanical over-slicing, prototype debt, broken invariants, or weak falsification tests.
- Skip for non-Rust languages (C#, Python, JavaScript/TypeScript) and non-code document tasks.

## 1. Ground Before Designing: Prior Art, Proven Crates, and Empirical Interfaces

- **Survey prior art first**: Before designing an algorithm, data structure, or crate topology, investigate prior research (arXiv, academic literature, RFCs, reference implementations, established systems case studies) so the solution rests on proven mathematical and engineering foundations.
- **Prefer battle-tested Rust crates**: Search and evaluate mature, well-maintained crates in the Rust ecosystem (inspecting `Cargo.toml`, API axioms, maintenance health, `unsafe` surface, and license/supply-chain fit) before writing custom parsers, solvers, allocators, renderers, or wire protocols. Write custom primitives only when no proven crate satisfies the exact domain axioms.
- **Measure external interfaces directly**: Never guess external contracts (CLIs, `cargo` subcommands, C FFI headers/ABIs, HTTP APIs, OS limits, wire formats, live runtimes). Inspect real `--help` output, actual headers/schemas, live endpoints, and exact `stdout`/`stderr` bytes and exit codes before integrating. Ban guessed IDs, guessed flags, arbitrary string/byte truncations, and unmeasured magic bounds.

## 2. Universal Structure, Domain Closure, and Deep Cohesive Modules

- **Universal property over enumeration**: Analyze the full input domain, codomain, governing axioms, and invariants before writing types or functions. Never encode an open, infinite, or evolving domain as a static lookup table, regex patchwork, or cascading `if`/`else if`/`match` special-case branches. Lift special cases to a single generative or algebraic mechanism (exhaustive algebraic data types, trait laws, formal grammar/AST parser, constraint solver, or parametric mapping) that handles the entire class uniformly.
- **Close the domain instead of patching boundaries**: Redesign the Rust representation, coordinate system, private-field newtype (`#[repr(transparent)]`), or type signature so boundary and degenerate cases obey the exact same law as interior cases. Parse invariants once at ingress (`TryFrom`, `NonZero*`, data-carrying `enum`s) so inner logic requires zero repetitive boundary patches.
- **Deep modules & orthogonal state factorization (Zero God Objects, Zero Over-Slicing)**:
  - Factor state along independent algebraic invariants: separate persistent topology, transient interaction state, layout/compute caches, and external I/O adapters into focused, disjoint domain structs composed via narrow field borrows—never bundle orthogonal lifecycles into an omnibus `&mut self` **God Object** or dump unrelated domains into a God shared-types crate.
  - Keep each cohesive state machine, algorithm, or invariant and its core operations together in one **deep, locally intelligible module** (up to an `~800` prod LOC circuit breaker) with a narrow public API and private internals. Never shatter a single cohesive mechanism into cyclic sibling files (`_part2`, `_aux`, `_wave*`), `3+`-hop pass-through wrapper chains, or 1-use micro-helpers that destroy local reasoning and human cognitive clarity.
- **Never assume undeclared axioms**: Do not silently assume commutativity, associativity, total float ordering (`f32`/`f64` `NaN`), UTF-8 validity on raw OS paths or bytes (`Path`/`OsStr`/`&[u8]`), non-empty slices, or fixed schemas unless explicitly guaranteed by the type or trait contract. Return an explicit typed verdict (`Result`/`Option`) rather than producing false positives or panics.

## 3. Hardest-First Descent (Zero Temporary, Prototype, or Staged Code)

- **Zero throwaway code**: Never write temporary hacks, prototypes, `todo!()`/`unimplemented!()` stubs, `.unwrap()`/`expect()`/`panic!()` shortcuts, or "fix later" scaffolding. Every module, type, trait, and function must be production-grade and structurally final from the first implementation.
- **No easy-to-hard staged implementation**: Never split development into "Phase 1 toy/simple version -> Phase 2 real version" stages that lock in weak early traits, lossy representations, or `.clone()` ownership debt.
- **Start at the hardest core**: Identify the mathematically deepest, most constrained, highest-risk Sans-IO core layer first (ownership and borrow-splitting model, lifetime/cancellation invariants, or core algebraic solver). Solve and lock down that core completely, then descend from it to simpler peripheral adapters, CLI, and I/O layers so every outer interface inherits the core's exact invariants.

## 4. Invariant-Preserving State and Failure Symmetry

Define every type and system invariant before mutating `&mut self`, collections, handles, or external state, and enforce it structurally across all execution paths (success, retry, `Err` early return, async `tokio::select!` cancellation, startup, and fallible teardown):

- **Single source of truth and clean reset**: State transitions maintain one authoritative representation; entering an empty, reset, or uninitialized state clears stale fields completely (via full struct replacement or `std::mem::take`) rather than leaking prior context.
- **Idempotent snapshots and atomic rollback**: Compute and validate all fallible operations (`?` / `.await`) in local staging values before committing infallibly, or use an RAII `Drop` rollback guard disarmed only on `.commit()`. Keep snapshots and rollback paths strictly idempotent and isolated from retry mutations.
- **Zero silent coercion or truncation**: Never coerce failed subprocesses (`ExitStatus`), non-zero exits, cancelled operations, or empty error payloads into valid defaults (`Ok(None)` / `Ok(Default::default())`), and never truncate result vectors before evaluating failures. Preserve causal diagnostics (`thiserror` `#[source]`) end to end.

## 5. Lean Falsification and Mandatory Double-Check

- **Keep verification lean**: Never generate excessive, redundant, or boilerplate-heavy test code. Write compact, high-signal unit, property (`proptest`), or metamorphic checks aimed directly at the system's invariants and real failure modes.
- **Falsify with counterexamples**: Actively test degenerate and boundary inputs (`0`, empty slices, `MAX` capacities/offsets, non-UTF-8 paths, non-finite floats, mid-operation `Err` rollback, cancel-safety), full state-transition round-trips, and real workloads. If a counterexample requires an ad-hoc `if` branch to pass, reject the patch and refactor the underlying structure until the general law handles it naturally.
- **Mandatory double-check**: After finishing all code changes and passing terminal verification (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test`, plus `archgate` gates when present), perform a second independent review pass over `git diff` and every modified file to confirm zero hardcoding, zero God-object coupling, zero mechanical over-slicing, intact failure-path invariants, and effortless top-down readability before reporting completion.
