---
trigger: glob
globs: "*.rs, Cargo.toml"
description: "STE + IronClad Rust invariants: cognitive clarity, deep modules (<= 800 prod LOC), anti-God-object, zero over-slicing, zero-panic, and isolated unsafe."
---

# Rust Production Invariants
- Never use `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, `dbg!()`, `.ok();`, `let _ = fut.await;`, or `.map_err(|_| ...)` in prod.
- Never use `#[allow(...)]` or `#![expect(...)]`; narrow pedantic `#[expect(clippy::..., reason = "...")]` only. Confine `unsafe` strictly to `allow_unsafe = true` FFI/SIMD crates with `// SAFETY:`.
- Never place `#[cfg(test)]`, `#[cfg(not(test))]`, or `cfg!(test)` inside prod functions; keep `#[cfg(test)] mod tests` at file bottom.
- Circuit-breaker ceiling <= 800 prod LOC (<= 1100 with inline tests): never slice cohesive < 500 LOC modules or create sibling cycles (`A <-> B`) / `_part2` files; split only genuine vertical sub-domains via `pub(super)` without `mod.rs`.
- Ban God structs (10+ orthogonal fields / omnibus `&mut self`) and 3+-hop pass-through wrapper chains; partition state into focused sub-structs passed via narrow field borrows.
- Maximize cognitive clarity: top-down file layout (public API first), linear 20-80 line functions (`<= 120` for flat `match` tables, `?`, `let ... else`), clean slice/iterator patterns, zero 1-use micro-helper shattering.
