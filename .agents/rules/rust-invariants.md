---
trigger: glob
globs: "*.rs, Cargo.toml"
description: "KRui + STE/UFE invariants: <= 800 file LOC circuit breaker, anti-God-object, zero over-slicing, pure CSS/IME/forbid(unsafe) guardrails, and cognitive clarity."
---

# KRui Rust Production Invariants
- Enforce `#![forbid(unsafe_code)]` across crates (sole exception `krui-android-ffi`: `#![deny(unsafe_code)]`, `0` `unsafe {}` blocks, `<= 10` `#[no_mangle]` with `// SAFETY:`).
- Ban prod `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, `dbg!()`, `#[allow(...)]`, Tier-1 `#[expect]`, `#[ignore]`, and hardcoded `Color::rgb(a)` in `apps/showcase/src` or `crates/ui/src`.
- File ceiling `<= 800` total LOC (`probe_and_bench_gates.rs` circuit breaker, NOT a 450-LOC split target): never slice cohesive `< 500` LOC modules or create `mod.rs`/`utils.rs`/`helpers.rs`/`_part2`/`_aux`/`_wave*` files; merge sibling cycles (`A <-> B`) back together and move bulky scenario tests to `tests/`.
- Ban God structs (`ViewTreeInner <= 8` fields; partition `10+`-field orthogonal lifecycles into focused sub-structs via narrow field borrows) and `3+`-hop 1-line pass-through wrapper chains / 1:1 mirror Config DTOs.
- Keep `krui-core` Sans-IO (no `winit`/`wgpu`, no blocking I/O on UI thread), single CSS ownership in `krui-css-engine`, Tier-1 0-relayout fast-path, and `ime_target` pinned during active composition.
- Maximize cognitive clarity: top-down file layout (public API first, `#[cfg(test)] mod tests` at bottom), linear `20-80` line functions (`<= 120` max, complexity `<= 20`), zero 1-use micro-helper shattering.
