set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Run after every edit (single-pass Clippy covers cargo check)
[unix]
fast:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    @if command -v archgate >/dev/null 2>&1; then archgate scan . --diff --no-cache --format text; else echo "DEGRADED (tool missing): archgate not installed"; fi
    @if command -v ast-grep >/dev/null 2>&1; then ast-grep scan; else echo "DEGRADED (tool missing): ast-grep not installed"; fi

[windows]
fast:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    @if (Get-Command archgate -ErrorAction SilentlyContinue) { archgate scan . --diff --no-cache --format text; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } } else { Write-Output "DEGRADED (tool missing): archgate not installed" }
    @if (Get-Command ast-grep -ErrorAction SilentlyContinue) { ast-grep scan; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } } else { Write-Output "DEGRADED (tool missing): ast-grep not installed" }

# Zero-footprint standalone ArchGate diff scan
archgate-scan:
    archgate scan . --diff --no-cache --format text

# Architecture §4 dependency allowlist, change-locality, and WASM footprint gates
arch-gate:
    cargo test -p krui-integration-tests --test architecture_dependency_gate --test change_locality_gate --test wasm_footprint_gate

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

# Cross-platform compile checks and raw wasm-release byte ceiling (P0 baseline 1,172,501 B + 5%)
[unix]
targets:
    cargo check --target wasm32-unknown-unknown -p krui --no-default-features --features web
    cargo check --target wasm32-unknown-unknown -p krui-showcase --no-default-features --features web-dom
    cargo check --target aarch64-linux-android -p krui-native -p krui-renderer -p krui-android-ffi -p krui-charts -p krui-bevy
    cargo check --target aarch64-apple-ios -p krui-native -p krui-renderer -p krui-charts -p krui-bevy
    cargo build --profile wasm-release --target wasm32-unknown-unknown --no-default-features --features web-dom -p krui-showcase --bin krui-showcase-wasm
    @size=$(wc -c < target/wasm32-unknown-unknown/wasm-release/krui-showcase-wasm.wasm); echo "raw wasm-release size: $size bytes (ceiling 1231127)"; test "$size" -le 1231127

[windows]
targets:
    cargo check --target wasm32-unknown-unknown -p krui --no-default-features --features web
    cargo check --target wasm32-unknown-unknown -p krui-showcase --no-default-features --features web-dom
    cargo check --target aarch64-linux-android -p krui-native -p krui-renderer -p krui-android-ffi -p krui-charts -p krui-bevy
    cargo check --target aarch64-apple-ios -p krui-native -p krui-renderer -p krui-charts -p krui-bevy
    cargo build --profile wasm-release --target wasm32-unknown-unknown --no-default-features --features web-dom -p krui-showcase --bin krui-showcase-wasm
    @$size = (Get-Item "target/wasm32-unknown-unknown/wasm-release/krui-showcase-wasm.wasm").Length; Write-Output "raw wasm-release size: $size bytes (ceiling 1231127)"; if ($size -gt 1231127) { Write-Error "WASM size $size exceeds ceiling 1231127"; exit 1 }

# Run before PR merge
merge-gate: verify deny targets mutants
    cargo bench --workspace --no-run
