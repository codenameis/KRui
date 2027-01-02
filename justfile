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

# Rebuild krui-cli and sync editors/vscode-krui into installed local VS Code extensions
vscode-sync:
    cargo build -p krui-cli
    node editors/vscode-krui/scripts/sync_installed_extension.js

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

# Cross-platform slim GPU-only build using stable Rust (`opt-level = "z"`, no CPU fallback)
[unix]
build-slim-stable:
    cargo build --profile slim --no-default-features --features desktop-slim -p krui-showcase --bin krui-showcase
    cargo build --profile slim --no-default-features --features desktop-gpu --example hello_world
    @ls -lh target/slim/krui-showcase target/slim/examples/hello_world

[windows]
build-slim-stable:
    cargo build --profile slim --no-default-features --features desktop-slim -p krui-showcase --bin krui-showcase
    cargo build --profile slim --no-default-features --features desktop-gpu,gpu-dx12 --example hello_world
    @Get-Item "target/slim/krui-showcase.exe", "target/slim/examples/hello_world.exe" | Select-Object Name, Length | Format-Table -AutoSize

# Distribution-only slim GPU-only build via Nightly `-Z build-std` (`panic=immediate-abort`)
[unix]
build-slim:
    @if ! rustup component list --installed --toolchain nightly 2>/dev/null | grep -q '^rust-src'; then echo "ERROR: run 'rustup component add rust-src --toolchain nightly'"; exit 1; fi
    @host=$(rustc -vV | sed -n 's/^host: //p'); \
    RUSTFLAGS="-Zunstable-options -Cpanic=immediate-abort -Z location-detail=none" cargo +nightly build --profile slim --target "$host" -Z build-std=std,panic_abort -Z build-std-features=optimize_for_size --no-default-features --features desktop-slim -p krui-showcase --bin krui-showcase && \
    RUSTFLAGS="-Zunstable-options -Cpanic=immediate-abort -Z location-detail=none" cargo +nightly build --profile slim --target "$host" -Z build-std=std,panic_abort -Z build-std-features=optimize_for_size --no-default-features --features desktop-gpu --example hello_world && \
    ls -lh "target/$host/slim/krui-showcase" "target/$host/slim/examples/hello_world"

[windows]
build-slim:
    @if (-not ((rustup component list --installed --toolchain nightly) -match '^rust-src')) { Write-Error "Run: rustup component add rust-src --toolchain nightly"; exit 1 }
    @$env:RUSTFLAGS = "-C target-feature=+crt-static -Zunstable-options -Cpanic=immediate-abort -Z location-detail=none"; \
    cargo +nightly build --profile slim --target x86_64-pc-windows-msvc -Z build-std=std,panic_abort -Z build-std-features=optimize_for_size --no-default-features --features desktop-slim -p krui-showcase --bin krui-showcase; \
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; \
    cargo +nightly build --profile slim --target x86_64-pc-windows-msvc -Z build-std=std,panic_abort -Z build-std-features=optimize_for_size --no-default-features --features desktop-gpu,gpu-dx12 --example hello_world; \
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }; \
    Get-Item "target/x86_64-pc-windows-msvc/slim/krui-showcase.exe", "target/x86_64-pc-windows-msvc/slim/examples/hello_world.exe" | Select-Object Name, Length | Format-Table -AutoSize
