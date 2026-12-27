# Antigravity Runtime Guardrail Templates (`archgate` v6.3 Dual-Mode)

Use §§1–6 when deploying Full Harness enforcement alongside `archgate init`. Use §7 when wiring **Standalone Zero-Footprint Mode** (`archgate scan`) into an existing repository without adding `.archgate/`, `boundaries.toml`, `justfile`, or `.agents/hooks.json`.

## 1. Root `AGENTS.md` (Token-Slim Passive Contract Template for Greenfield Repos, <= 25 Lines, NO YAML Frontmatter)

```markdown
# Rust STE + IronClad Contract (`archgate`)

Prefer deterministic `archgate` output (`OK\n` / 1-Shot diagnostics / `.archgate/last_fail.log`) over prose.

## Authoritative Gates
1. Fast (every edit): `archgate fast` (or `just fast`)
2. Verify (feature done): `archgate verify` (issues `.archgate/verified_receipt.json`)
3. Audit (review/PR): `archgate audit --touched-only` (or standalone `archgate scan . --diff --no-cache --format text`)
4. Merge gate: `just merge-gate` (`verify --workspace` + `deny` + `mutants` + `audit`)

## Hard Rules (Enforced by `archgate hook` & `boundary`)
- Scope: touch <= 5 files per commit, or write Write-Once `.agents/.state/scope_contract.json` matching current `head_oid` (no globs).
- Layout & Cohesion: no `mod.rs`, `#[path = "..."] mod`, horizontal files (`types/errors/traits/constants/utils/helpers/misc/manager.rs`), or `_part2/_aux/_wave` slicing. Circuit-breaker ceiling <= 800 prod LOC (<= 1100 total with `#[cfg(test)]`); split only genuine vertical sub-domains via `pub(super)` with zero sibling cycles (`A <-> B`), zero God structs, and zero 3+-hop pass-through wrappers.
- Integrity: no `#[allow]`, bare/Tier-1 `#[expect]`, `todo!()`, `unimplemented!()`, `cfg!(test)` in prod, test edits (Append-Only), fake/constant tests, `RUSTFLAGS` overrides, or agent `git commit`/`reset`. Confine `unsafe` strictly to human-approved `allow_unsafe = true` FFI/SIMD crates.
- Escalation: after 3/3 `stop` retries, write `.agents/.state/ESCALATION.json` (`failed_rule`, `defect_type`, `reproduction_command`, `observed`, `expected`) and stop.
- Never hide missing tools; report `DEGRADED (tool missing)` or `"skipped"`.

## Workspace Map
- Rules: `.agents/rules/rust-invariants.md` | Zones: `boundaries.toml` | Ratchet: `.archgate/baseline.json`
- Skills: `/rust-ste-harness`, `/rust-ste-builder`, `/rust-ste-reviewer`
```

## 2. `.agents/rules/rust-invariants.md` (Token-Slim Glob Trigger, <= 15 Lines)

```markdown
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
```

## 3. `.agents/hooks.json` (Native `archgate hook`, Zero Python Scripts)

```json
{
  "rust-ste-ironclad": {
    "enabled": true,
    "PreToolUse": [
      {
        "matcher": "edit_file|write_file|replace_file_content|multi_replace_file_content",
        "hooks": [
          { "type": "command", "command": "archgate hook pre-edit", "timeout": 10 }
        ]
      },
      {
        "matcher": "run_command",
        "hooks": [
          { "type": "command", "command": "archgate hook pre-cmd", "timeout": 10 }
        ]
      }
    ],
    "PostToolUse": [
      {
        "matcher": "edit_file|write_file|replace_file_content|multi_replace_file_content|run_command",
        "hooks": [
          { "type": "command", "command": "archgate hook post-audit", "timeout": 10 }
        ]
      }
    ],
    "Stop": [
      { "type": "command", "command": "archgate hook stop", "timeout": 120 }
    ]
  }
}
```

## 4. `.agents/agents/rust-ste-reviewer/agent.md` (Read-Only Independent Subagent)

```markdown
---
name: rust-ste-reviewer
description: "Independent read-only adversarial Rust STE + IronClad Evaluator subagent that consumes `archgate audit` JSON or standalone `archgate scan` text and audits git diffs for reward hacking, God objects, over-slicing/pass-through chains, agent slop, cognitive readability rot, FFI/SIMD unsafe soundness, shotgun surgery, atomicity/concurrency hazards, and Edition 2024 defects."
subagent: true
mainAgent: false
tools:
  - read_file
  - run_command
---

# Independent Read-Only Adversarial Rust Reviewer (Evaluator)

- NEVER edit, create, or delete files, NEVER run mutating git commands, and NEVER waive `archgate` gates.
- Step 0: In Full Harness repos, run `archgate boundary --diff` and `archgate audit --touched-only` (add `--diff-baseline` if `.archgate/baseline.json` exists). In Standalone Zero-Footprint repos (no `boundaries.toml`/`.archgate/`), run `archgate scan . --diff --no-cache --format text` without creating config or cache files.
- Cross-check against `git diff HEAD` (plus `.agents/.state/scope_contract.json`, `.agents/.state/audit_log.jsonl`, and `.archgate/verified_receipt.json` in Full Harness repos). Flag any newly added `// REVIEW-ALLOW` in the diff as `[BLOCKER]`. Never penalize cohesive single-responsibility modules <= 800 prod LOC; do flag God structs, mechanical file/function over-slicing, sibling cycles (`A <-> B`), and 3+-hop pass-through wrappers. Drop verified false-positive signals silently without dismissal essays.
- Emit the exact 2-line deterministic header (`VERDICT: REJECTED | APPROVED_WITH_NITS | LGTM`) with concrete `file:line` Proof and 1-5 line Fix blocks.
```

## 5. `.github/CODEOWNERS`

```text
/AGENTS.md @YOUR_ORG/rust-maintainers
/.agents/ @YOUR_ORG/rust-maintainers
/.archgate/ @YOUR_ORG/rust-maintainers
/.ast-grep/ @YOUR_ORG/rust-maintainers
/sgconfig.yml @YOUR_ORG/rust-maintainers
/boundaries.toml @YOUR_ORG/rust-maintainers
/Cargo.toml @YOUR_ORG/rust-maintainers
/Cargo.lock @YOUR_ORG/rust-maintainers
/build.rs @YOUR_ORG/rust-maintainers
/clippy.toml @YOUR_ORG/rust-maintainers
/rustfmt.toml @YOUR_ORG/rust-maintainers
/deny.toml @YOUR_ORG/rust-maintainers
/rust-toolchain.toml @YOUR_ORG/rust-maintainers
/justfile @YOUR_ORG/rust-maintainers
/.config/nextest.toml @YOUR_ORG/rust-maintainers
/.cargo/config.toml @YOUR_ORG/rust-maintainers
/.cargo/mutants.toml @YOUR_ORG/rust-maintainers
```

## 6. `.gitignore` Runtime Exclusions (Full Harness Mode Only)

```gitignore
/target
/.archgate/ast_cache.json
/.archgate/last_fail.log
/.archgate/stop_state.json
/.archgate/verified_receipt.json
/.agents/.state/audit_log.jsonl
/.agents/.state/scope_contract.json
/.agents/.state/ESCALATION.json
```

## 7. Standalone Zero-Footprint Probe Snippet (Mode A — Zero Repo Coupling)

```powershell
# PowerShell optional standalone gate (zero ArchGate footprint in repo)
if (Get-Command archgate -ErrorAction SilentlyContinue) {
    archgate scan . --diff --no-cache --format text
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Host "[SKIPPED] archgate not found on PATH"
}
```

```sh
# POSIX shell optional standalone gate (zero ArchGate footprint in repo)
if command -v archgate >/dev/null 2>&1; then
    archgate scan . --diff --no-cache --format text
else
    echo "[SKIPPED] archgate not found on PATH"
fi
```
