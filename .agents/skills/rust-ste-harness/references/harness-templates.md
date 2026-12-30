# Verified Rust Edition 2024 Harness Configuration Templates (`archgate` v6.3 Dual-Mode)

- **Standalone Zero-Footprint Mode (Clippy-Style):** Do NOT drop these harness files into a repository that must stay independent of ArchGate. Run `archgate scan . --diff --no-cache --format text` directly alongside `cargo fmt`, `cargo clippy`, and `cargo test` (see `references/antigravity-runtime.md` §7 for optional probe-script wiring).
- **Full Harness Mode:** Prefer `archgate init` when `archgate` is installed. Use these verified templates when patching `Cargo.toml`, customizing `boundaries.toml`, adding an isolated FFI/SIMD crate, wiring `just kani`, or bootstrapping in fallback mode.

## 1. `rust-toolchain.toml`

Pin stable Rust so `-D warnings` never breaks unexpectedly on compiler upgrades.

```toml
[toolchain]
channel = "1.100.1"
components = ["rustfmt", "clippy"]
```

## 2. Root `Cargo.toml` (`[workspace.lints]` + Explicit Integration Target)

Every standard member crate `Cargo.toml` must inherit workspace lints with `[lints]\nworkspace = true` (for single-crate repos, replace `[workspace.lints.*]` with `[lints.*]`).

Always declare `[[test]]` explicitly when consolidating integration tests in `tests/integration/main.rs` so Cargo's `autotests` does not silently skip subdirectory tests:

```toml
[[test]]
name = "integration"
path = "tests/integration/main.rs"
```

Root `Cargo.toml` workspace lint specification:

```toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"
rust-version = "1.100"

[workspace.lints.rust]
unsafe_code = "deny"
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
unfulfilled_lint_expectations = "deny"
unreachable_pub = "deny"
let_underscore_drop = "deny"
missing_debug_implementations = "warn"
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }

[workspace.lints.clippy]
perf = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }

# Prevent pedantic noise from causing naming collisions or doc-slop bloat
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"

# Zero-panic & anti-stub gates (Hard Deny)
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
unimplemented = "deny"
unreachable = "deny"
unwrap_in_result = "deny"
panic_in_result_fn = "deny"
get_unwrap = "deny"
indexing_slicing = "deny"
string_slice = "warn"

# Anti-silent-failure & anti-error-swallowing gates (Hard Deny)
let_underscore_must_use = "deny"
let_underscore_future = "deny"
let_underscore_untyped = "warn"
unused_result_ok = "deny"
map_err_ignore = "deny"
assertions_on_result_states = "warn"

# Anti-lint-bypass gates (Forces narrow pedantic #[expect(..., reason = "...")])
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
items_after_test_module = "deny"

# Concurrency, async & minimal-scope unsafe discipline
await_holding_lock = "deny"
await_holding_refcell_ref = "deny"
rc_mutex = "deny"
large_futures = "warn"
mem_forget = "deny"
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "deny"

# Cohesion, exhaustiveness, readability & banned API enforcement
wildcard_imports = "deny"
wildcard_enum_match_arm = "deny"
rest_pat_in_fully_bound_structs = "warn"
cognitive_complexity = "warn"
clone_on_ref_ptr = "warn"
disallowed_methods = "deny"
disallowed_types = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"

# Numeric safety
float_cmp = "warn"
cast_sign_loss = "warn"
cast_possible_truncation = "warn"
cast_possible_wrap = "warn"

[profile.release]
lto = "thin"
codegen-units = 1
strip = "symbols"
```

### 2b. Isolated FFI / SIMD Leaf Crate `Cargo.toml` (`allow_unsafe = true` Zone Only)

Cargo does not support partial overrides over `[lints] workspace = true`. For a dedicated FFI or benchmark-proven SIMD crate (`crates/*-sys`, `*-ffi`, `*-simd`) explicitly registered in an `allow_unsafe = true` zone in `boundaries.toml`, declare this dedicated safety table instead of `workspace = true` (human-approved and protected by `SCOPE-003`):

When writing Kani formal verification harnesses inside `#[cfg(kani)]` modules (`#[kani::proof]`), specify explicit `#[kani::unwind(N)]` bounds on loops, audit every `kani::assume(...)` against actual production guards, and verify with `just kani` (or `just kani-harness <name>`).

```toml
# crates/<project>-simd/Cargo.toml (ONLY for human-approved allow_unsafe = true zones)
[lints.rust]
unsafe_code = "allow"
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
unfulfilled_lint_expectations = "deny"
unreachable_pub = "deny"
let_underscore_drop = "deny"
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }

[lints.clippy]
perf = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"

# Mandatory unsafe auditability (1 op per block + explicit SAFETY proof)
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "deny"
missing_safety_doc = "deny"
cast_ptr_alignment = "deny"
ptr_as_ptr = "deny"

# Preserve all anti-slop, zero-panic, anti-bypass & silent-failure gates
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
unimplemented = "deny"
unreachable = "deny"
unwrap_in_result = "deny"
panic_in_result_fn = "deny"
get_unwrap = "deny"
indexing_slicing = "deny"
let_underscore_must_use = "deny"
let_underscore_future = "deny"
unused_result_ok = "deny"
map_err_ignore = "deny"
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
items_after_test_module = "deny"
mem_forget = "deny"
wildcard_imports = "deny"
wildcard_enum_match_arm = "deny"
disallowed_methods = "deny"
disallowed_types = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"
```

## 3. `boundaries.toml` (`archgate` Unidirectional Zone DAG)

Customize zones per repository; `archgate` treats `src/<comp>.rs` and `src/<comp>/**` as a single component under `allow_intra_zone = false`. Optional `allow_unsafe = false` (default) may only be set to `true` on crate-level FFI/SIMD isolation zones.

```toml
allow_prelude_glob = true
receipt_extra_globs = ["templates/**"]

[[zones]]
name = "core"
profile = "domain_model"
modules = ["domain"]
allow_depends_on = []
allow_intra_zone = true
allow_unsafe = false
forbid_crates = []

# Optional crate-level FFI/SIMD isolation zone (multi-crate workspaces only):
# [[zones]]
# name = "ffi_simd"
# profile = "adapter"
# crates = ["myproj-simd"]
# allow_depends_on = ["core"]
# allow_intra_zone = false
# allow_unsafe = true
# forbid_crates = []

[[zones]]
name = "application"
profile = "application"
modules = ["service"]
allow_depends_on = ["core"]
allow_intra_zone = false
forbid_crates = []

[[zones]]
name = "shell"
profile = "app_shell"
modules = ["cli", "main"]
allow_depends_on = ["core", "application"]
allow_intra_zone = true
forbid_crates = []
```

## 4. `clippy.toml`

```toml
# Allow test idioms ONLY inside #[cfg(test)] / tests/integration/main.rs (#![cfg(test)])
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-indexing-slicing-in-tests = true
allow-panic-in-tests = true
allow-dbg-in-tests = false
allow-print-in-tests = true

# Cognitive Clarity & Anti-Micro-Slicing Guardrails
# Thresholds prevent spaghetti functions without forcing flat match tables to shatter into micro-helpers.
cognitive-complexity-threshold = 20
too-many-lines-threshold = 120
too-many-arguments-threshold = 6
max-fn-params-bools = 1
max-struct-bools = 2
future-size-threshold = 10000

# Optional for async/Tokio crates (uncomment along with await_holding_invalid_type = "deny"):
# await-holding-invalid-types = [
#     { path = "tokio::sync::MutexGuard", reason = "Drop async mutex guard before .await to prevent deadlock/starvation." },
#     { path = "tokio::sync::RwLockReadGuard", reason = "Drop async RwLock read guard before .await." },
#     { path = "tokio::sync::RwLockWriteGuard", reason = "Drop async RwLock write guard before .await." },
# ]

# Disallowed escape hatches & non-deterministic globals
disallowed-macros = [
    { path = "std::dbg", reason = "Remove dbg!() before completion; use structured tracing in adapters." },
]

disallowed-methods = [
    { path = "std::process::exit", reason = "Do not bypass destructors or fake exit(0) in tests; return Result or ExitCode." },
    { path = "std::mem::forget", reason = "Avoid silent resource leaks; use ManuallyDrop with explicit justification." },
    { path = "tokio::sync::mpsc::unbounded_channel", reason = "Use bounded tokio::sync::mpsc::channel(cap) to enforce backpressure." },
    { path = "std::sync::mpsc::channel", reason = "Use bounded sync_channel(cap) or flume/crossbeam bounded channels." },
    { path = "std::time::SystemTime::now", reason = "Use std::time::Instant for elapsed durations or inject a Clock boundary in adapters." },
    { path = "std::thread::sleep", reason = "Never block async workers or UI threads; justify via #[expect] only in dedicated OS-thread adapters." },
    { path = "std::env::set_var", reason = "Process-global env mutation is unsafe in Edition 2024; inject validated Config structs instead." },
    { path = "std::env::remove_var", reason = "Process-global env mutation is unsafe in Edition 2024; inject validated Config structs instead." },
]
```

## 5. `rustfmt.toml` (Stable-Only Options)

```toml
edition = "2024"
max_width = 100
newline_style = "Unix"
use_field_init_shorthand = true
use_try_shorthand = true
use_small_heuristics = "Default"
```

## 6. `deny.toml` (`cargo-deny` Modern Schema)

```toml
[advisories]
yanked = "deny"
ignore = []

[licenses]
allow = [
    "MIT",
    "Apache-2.0",
    "Unicode-3.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
]

[bans]
multiple-versions = "warn"
wildcards = "deny"
highlight = "all"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
allow-registry = ["https://github.com/rust-lang/crates.io-index"]
```

## 7. `.config/nextest.toml`, `.cargo/mutants.toml`, and `.cargo/config.toml`

```toml
# .config/nextest.toml
[profile.default]
fail-fast = true
retries = 0
slow-timeout = { period = "15s", terminate-after = 2 }

[profile.ci]
fail-fast = false
retries = 0
slow-timeout = { period = "30s", terminate-after = 2 }
```

```toml
# .cargo/mutants.toml
test_tool = "nextest"
timeout_multiplier = 3.0
minimum_test_timeout = 20
exclude_globs = ["benches/**", "examples/**"]
exclude_re = ["impl (Debug|Display) for"]
```

```toml
# .cargo/config.toml (Linux LLD / Windows rust-lld; switch to -fuse-ld=mold on Linux if installed)
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=lld"]

[target.aarch64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=lld"]

[target.x86_64-pc-windows-msvc]
linker = "rust-lld.exe"
```

## 8. `sgconfig.yml` & `.ast-grep/rules/rust-ironclad.yml`

Note: `archgate boundary` already enforces Tier-1 Ironclad rules via built-in `syn` even when `ast-grep` is missing. Keep `let _ =` out of `ast-grep` (delegated to type-aware Clippy `let_underscore_must_use`).

```yaml
# sgconfig.yml
ruleDirs:
  - .ast-grep/rules
```

```yaml
# .ast-grep/rules/rust-ironclad.yml
id: rust-no-tautology-assert-true
language: rust
severity: error
message: "Tautological `assert!(true)` detected. Assert a real observable postcondition."
rule:
  pattern: assert!(true)
---
id: rust-no-tautology-assert-eq-self
language: rust
severity: error
message: "Tautological `assert_eq!($X, $X)` detected. Compare observed output against an independent expectation."
rule:
  pattern: assert_eq!($X, $X)
---
id: rust-no-unexplained-ignore
language: rust
severity: error
message: "Bare `#[ignore]` attribute without explicit tracking reason is forbidden."
rule:
  kind: attribute_item
  regex: '^#\[ignore\]$'
---
id: rust-no-allow-outer
language: rust
severity: error
message: "Silent `#[allow(...)]` is forbidden; fix the root cause or use narrow pedantic `#[expect(..., reason = \"...\")]`."
rule:
  kind: attribute_item
  regex: '^#\[allow\('
---
id: rust-no-allow-or-expect-inner
language: rust
severity: error
message: "Module/crate-wide `#![allow(...)]` and `#![expect(...)]` are forbidden."
rule:
  kind: inner_attribute_item
  regex: '^#!\[(allow|expect)\('
---
id: rust-no-mutants-skip
language: rust
severity: error
message: "`#[mutants::skip]` / `#![mutants::skip]` is forbidden; record human-approved equivalents in `.archgate/mutant_exceptions.toml`."
rule:
  any:
    - kind: attribute_item
      regex: '^#\[mutants::skip'
    - kind: inner_attribute_item
      regex: '^#!\[mutants::skip'
---
id: rust-no-cfg-test-macro-in-src
language: rust
severity: error
files:
  - "src/**/*.rs"
  - "crates/**/src/**/*.rs"
message: "`cfg!(test)` inside production source is forbidden."
rule:
  pattern: cfg!(test)
---
id: rust-no-deny-warnings-in-source
language: rust
severity: error
message: "Do not hardcode `#![deny(warnings)]` in `.rs` files; pass `-D warnings` via `archgate`/CI."
rule:
  kind: inner_attribute_item
  regex: '^#!\[deny\(warnings\)\]$'
---
id: rust-no-hardcoded-localhost-in-src
language: rust
severity: error
files:
  - "src/**/*.rs"
  - "crates/**/src/**/*.rs"
ignores:
  - "**/*_test.rs"
message: "Hardcoded localhost/127.0.0.1 endpoint inside production source; inject via typed Config."
rule:
  kind: string_literal
  regex: '^"https?://(127\.0\.0\.1|localhost)'
  not:
    inside:
      kind: mod_item
      follows:
        kind: attribute_item
        regex: 'cfg\(test\)'
      stopBy: end
```

## 9. `justfile` (Cross-Platform Thin Wrapper Over `archgate` + Optional `kani`)

```just
set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Check harness template drift
init-check:
    archgate init --check

# Architectural, DAG, scope, and Tier-1 Ironclad check
boundary:
    archgate boundary --diff

# Standalone Clippy-style scan (boundary + audit, zero cache/config footprint)
scan:
    archgate scan . --diff --no-cache --format text

# Fast gate after every edit (OK\n on pass; 1-Shot tiered diagnostics + .archgate/last_fail.log on fail)
fast:
    archgate fast

# Feature completion verify (writes .archgate/verified_receipt.json on pass)
verify:
    archgate verify

# Supply-chain and license check
deny:
    archgate deny

# Diff-scoped mutation testing (unpolluted temp GIT_INDEX_FILE)
mutants:
    archgate mutants

# Audit-only cohesion, shotgun surgery, circuit-breaker LOC bloat, and risk signals (single-line Minified JSON)
audit:
    archgate audit --touched-only

# Full-repo audit
audit-full:
    archgate audit --full-repo

# Optional formal verification with Kani (bounded model checking for #[kani::proof] harnesses)
kani *ARGS:
    cargo kani --workspace --output-format=terse {{ARGS}}

# Run a single Kani proof harness with exact match
kani-harness NAME:
    cargo kani --workspace --harness {{NAME}} --exact

# Run before PR merge
merge-gate:
    archgate verify --workspace
    archgate deny
    archgate mutants
    archgate audit --touched-only
    cargo bench --workspace --no-run
```

## 10. Consolidated Integration Test Root (`tests/integration/main.rs`)

```rust
#![cfg(test)]
// Ensures clippy.toml allow-*-in-tests exemptions apply to every helper module in this binary.
// Declare `[[test]] name = "integration" path = "tests/integration/main.rs"` in Cargo.toml.
```
