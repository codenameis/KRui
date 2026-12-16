---
trigger: glob
globs: "*.rs, Cargo.toml"
description: "STE + IronClad Rust production invariants: human-readable linear flow, zero-slop, zero-panic, clippy::perf, dual-LOC modularity, and isolated FFI/SIMD unsafe."
---

# Rust Production Invariants
- Never use `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, `dbg!()`, `.ok();`, `let _ = fut.await;`, or `.map_err(|_| ...)` in prod.
- Never use `#[allow(...)]` or `#![expect(...)]`; narrow pedantic `#[expect(clippy::..., reason = "...")]` only. Confine `unsafe` strictly to `allow_unsafe = true` FFI/SIMD crates with `// SAFETY:`.
- Never place `#[cfg(test)]`, `#[cfg(not(test))]`, or `cfg!(test)` inside prod functions; keep `#[cfg(test)] mod tests` at file bottom.
- Keep prod code <= 450 LOC (total <= 800 LOC with inline tests); split multi-pass modules into `src/<feature>/<pass>.rs` via `pub(super)` without `mod.rs`.
- Prefer clean slice patterns (`let [head, rest @ ..]`), iterators, and borrow splitting over `for i in 0..len`, chained `.get().ok_or()?` clutter, or `.clone()`.
- Write linear 15-45 line functions (`?`, `let ... else`); do not shatter into 1-use <= 6-line helpers or add narrating comment slop.
