# Verified Rust Harness Configuration Templates (`archgate` v6.3 Dual-Mode)

- **Standalone Zero-Footprint Mode (Clippy-Style):** Do NOT drop these harness files into a repository that must stay independent of ArchGate. Run `archgate scan . --diff --no-cache --format text` directly alongside `cargo fmt`, `cargo clippy`, and `cargo test` (see `references/antigravity-runtime.md` §7).
- **Full Harness Mode:** Prefer `archgate init` when `archgate` is installed. Use these verified templates when bootstrapping greenfield workspaces or adding isolated FFI/SIMD crates.

## 1. `rust-toolchain.toml`

```toml
[toolchain]
channel = "1.100.1"
components = ["rustfmt", "clippy"]
```

## 2. Greenfield Root `Cargo.toml` (`[workspace.lints]` + Explicit Integration Target)

```toml
[[test]]
name = "integration"
path = "tests/integration/main.rs"
```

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

[workspace.lints.clippy]
perf = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"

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

let_underscore_must_use = "deny"
let_underscore_future = "deny"
let_underscore_untyped = "warn"
unused_result_ok = "deny"
map_err_ignore = "deny"
assertions_on_result_states = "warn"

allow_attributes = "deny"
allow_attributes_without_reason = "deny"
items_after_test_module = "deny"

await_holding_lock = "deny"
await_holding_refcell_ref = "deny"
rc_mutex = "deny"
large_futures = "warn"
mem_forget = "deny"
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "deny"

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

float_cmp = "warn"
cast_sign_loss = "warn"
cast_possible_truncation = "warn"
cast_possible_wrap = "warn"
```

### 2b. Isolated FFI / SIMD Leaf Crate `Cargo.toml` (`allow_unsafe = true` Zone Only)

```toml
[lints.rust]
unsafe_code = "allow"
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
unfulfilled_lint_expectations = "deny"
unreachable_pub = "deny"
let_underscore_drop = "deny"

[lints.clippy]
perf = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "deny"
missing_safety_doc = "deny"
cast_ptr_alignment = "deny"
ptr_as_ptr = "deny"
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
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-indexing-slicing-in-tests = true
allow-panic-in-tests = true
allow-dbg-in-tests = false
allow-print-in-tests = true

cognitive-complexity-threshold = 20
too-many-lines-threshold = 120
too-many-arguments-threshold = 6
max-fn-params-bools = 1
max-struct-bools = 2
future-size-threshold = 10000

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

## 5. `rustfmt.toml`

```toml
edition = "2024"
max_width = 100
newline_style = "Unix"
use_field_init_shorthand = true
use_try_shorthand = true
use_small_heuristics = "Default"
```

## 6. `deny.toml` (`cargo-deny` v2 Schema)

```toml
[advisories]
version = 2
yanked = "deny"

[licenses]
version = 2
allow = [
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Zlib",
    "CC0-1.0",
    "MPL-2.0",
]

[bans]
multiple-versions = "warn"
wildcards = "deny"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
allow-registry = ["https://github.com/rust-lang/crates.io-index"]
```
