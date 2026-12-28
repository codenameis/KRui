set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Run after every edit (single-pass Clippy covers cargo check)
[unix]
fast:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    @if command -v ast-grep >/dev/null 2>&1; then ast-grep scan; else echo "DEGRADED (tool missing): ast-grep not installed"; fi

[windows]
fast:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    @if (Get-Command ast-grep -ErrorAction SilentlyContinue) { ast-grep scan; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } } else { Write-Output "DEGRADED (tool missing): ast-grep not installed" }

# Architecture §4 dependency allowlist, module DAG, and Sans-IO gate
arch-gate:
    cargo test -p krui-integration-tests --test architecture_dependency_gate

# Run on feature completion (nextest skips doctests, so run --doc explicitly)
[unix]
verify: fast arch-gate
    @if command -v cargo-nextest >/dev/null 2>&1; then cargo nextest run --workspace; else cargo test --workspace; fi
    cargo test --doc --workspace
    cargo doc --workspace --no-deps

[windows]
verify: fast arch-gate
    @if (Get-Command cargo-nextest -ErrorAction SilentlyContinue) { cargo nextest run --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } } else { cargo test --workspace; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } }
    cargo test --doc --workspace
    cargo doc --workspace --no-deps

# Supply-chain and license check
deny:
    cargo deny check

# Diff-scoped mutation testing (uses git diff --output for raw UTF-8 on Windows PowerShell)
[unix]
mutants:
    git add -N .
    git diff --output=/tmp/ironclad-pr.diff HEAD
    @if [ -s /tmp/ironclad-pr.diff ]; then cargo mutants --in-diff /tmp/ironclad-pr.diff --test-tool=nextest; else echo "No diff against HEAD; skipping mutants."; fi

[windows]
mutants:
    git add -N .
    git diff --output="$env:TEMP\ironclad-pr.diff" HEAD
    @if ((Test-Path "$env:TEMP\ironclad-pr.diff") -and ((Get-Item "$env:TEMP\ironclad-pr.diff").Length -gt 0)) { cargo mutants --in-diff "$env:TEMP\ironclad-pr.diff" --test-tool=nextest; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } } else { Write-Output "No diff against HEAD; skipping mutants." }

# Run before PR merge
merge-gate: verify deny mutants
    cargo bench --workspace --no-run
