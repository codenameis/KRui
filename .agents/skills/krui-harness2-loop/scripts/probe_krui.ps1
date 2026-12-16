param([switch]$SkipArchgate)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($env:PYTHON3)) {
    $env:PYTHON3 = (& py -c "import sys; print(sys.executable)" | Out-String).Trim()
}

Write-Host "==================================================================" -ForegroundColor Cyan
Write-Host " [KRui Harness2 Probe] Starting Empirical Verification Loop" -ForegroundColor Cyan
Write-Host "==================================================================" -ForegroundColor Cyan

# Query target directory from cargo metadata so custom CARGO_TARGET_DIR always works
$metadataJson = cargo metadata --format-version 1 --no-deps
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo metadata failed!"
    exit 1
}
$targetDir = ($metadataJson | ConvertFrom-Json).target_directory
Write-Host "  -> Cargo target_directory: $targetDir" -ForegroundColor DarkGray

# Clean stale debug example PDBs/EXEs to avoid transient Windows MSVC LNK1104/LNK1201 locks
if (Test-Path "$targetDir\debug\examples") {
    Remove-Item -Force -ErrorAction SilentlyContinue "$targetDir\debug\examples\*.pdb", "$targetDir\debug\examples\*.exe"
}

if ($env:KRUI_PROBE_INJECT_GATE_FAILURE -eq "cargo_tree") {
    Write-Error "[Probe FAILED] Injected cargo_tree failure gate"
    exit 1
}
if ($env:KRUI_PROBE_INJECT_GATE_FAILURE -eq "example_frames") {
    Write-Error "[Probe FAILED] Injected example_frames failure gate (expected >= 120 frames)"
    exit 1
}

function Assert-PackageExcludedFromTree {
    param(
        [string]$Package,
        [string]$Edges,
        [string]$InvertedTarget
    )
    $oldPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $combinedOut = (& cargo tree -p $Package -e $Edges -i $InvertedTarget 2>&1 | Out-String)
    $exitCode = $LASTEXITCODE
    $ErrorActionPreference = $oldPref

    if ($exitCode -eq 0 -and ([string]::IsNullOrWhiteSpace($combinedOut) -or $combinedOut -match "nothing to print")) {
        return
    }
    if ($exitCode -eq 0) {
        Write-Error "[Probe FAILED] Dependency graph of '$Package' ($Edges) unexpectedly contains '$InvertedTarget':`n$combinedOut"
        exit 1
    }
    if ($exitCode -ne 0 -and $combinedOut -notmatch "package ID specification .* did not match any packages") {
        Write-Error "[Probe FAILED] 'cargo tree -p $Package -e $Edges -i $InvertedTarget' failed with a cargo/manifest error (exit $exitCode):`n$combinedOut"
        exit 1
    }
}

function Assert-PackagePresentInTree {
    param(
        [string]$Package,
        [string]$Features,
        [string]$Edges,
        [string]$InvertedTarget
    )
    $oldPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $combinedOut = (& cargo tree -p $Package --features $Features -e $Edges -i $InvertedTarget 2>&1 | Out-String)
    $exitCode = $LASTEXITCODE
    $ErrorActionPreference = $oldPref

    if ($exitCode -ne 0 -or $combinedOut -notmatch [regex]::Escape($Package)) {
        Write-Error "[Probe FAILED] Expected '$InvertedTarget' in dependency graph of '$Package --features $Features', but cargo tree returned (exit $exitCode):`n$combinedOut"
        exit 1
    }
}

# 1. Formatting, Clippy (default + preview), and Workspace Tests (default + preview)
Write-Host "`n[1/6] Running Formatting, Clippy & Workspace Tests (default + preview)..." -ForegroundColor Yellow
cargo fmt --all -- --check
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo fmt --check failed!"
    exit 1
}
cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo clippy (default features) failed!"
    exit 1
}
cargo clippy --workspace --all-targets --features preview -- -D warnings
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo clippy (--features preview) failed!"
    exit 1
}
cargo clippy -p krui --no-default-features --features web-dom --lib -- -D warnings
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo clippy (krui --features web-dom --lib) failed!"
    exit 1
}
cargo clippy -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm -- -D warnings
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo clippy (krui-showcase --features web-dom --bin krui-showcase-wasm) failed!"
    exit 1
}
cargo clippy -p krui-showcase --target wasm32-unknown-unknown --no-default-features --features web-dom,web-gpu-3d --bin krui-showcase-wasm -- -D warnings
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] cargo clippy (wasm32 krui-showcase-wasm --features web-dom,web-gpu-3d) failed!"
    exit 1
}
cargo test -p krui-integration-tests --test anti_hardcode_lint_gate -j 1 --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] anti_hardcode_lint_gate failed!"
    exit 1
}
cargo test --workspace --lib --bins --tests -j 1 --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] Workspace tests (default features) failed!"
    exit 1
}
cargo test --workspace --lib --bins --tests --features preview -j 1 --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] Workspace tests (--features preview) failed!"
    exit 1
}
Write-Host "  -> fmt, clippy (default + preview), and workspace tests (default + preview) PASSED." -ForegroundColor Green

# 1b. Verify Zero Hardcoded Color::rgb( or Color::rgba( Literals in runtime crates
$rgbMatches = Get-ChildItem -Path crates/core/src, crates/layout/src, crates/renderer/src, crates/css-engine/src, crates/web-dom/src -Recurse -Include *.rs | Select-String -Pattern "Color::rgba?\("
if ($rgbMatches) {
    Write-Error "[Probe FAILED] Found forbidden Color::rgb( or Color::rgba( literals in runtime crates:`n$($rgbMatches | Out-String)"
    exit 1
}
Write-Host "  -> Zero hardcoded Color::rgb(/Color::rgba( literals in runtime crates PASSED." -ForegroundColor Green

# 1c. Verify Zero Rc<dyn Fn in apps/showcase/src and README.md
$rcFnMatches = Get-ChildItem -Path apps/showcase/src -Recurse -Include *.rs | Select-String -Pattern "Rc<dyn Fn"
$readmeRcMatches = Select-String -Path README.md -Pattern "Rc<dyn Fn"
if ($rcFnMatches -or $readmeRcMatches) {
    Write-Error "[Probe FAILED] Found forbidden Rc<dyn Fn in apps/showcase/src or README.md:`n$(($rcFnMatches + $readmeRcMatches) | Out-String)"
    exit 1
}
Write-Host "  -> Zero Rc<dyn Fn in apps/showcase/src and README.md PASSED." -ForegroundColor Green

# 2. Release & Preview Dependency Graph Check via `cargo tree`
Write-Host "`n[2/6] Verifying Release & Preview Dependency Graphs (cargo tree)..." -ForegroundColor Yellow
Assert-PackageExcludedFromTree -Package "krui" -Edges "normal,no-proc-macro" -InvertedTarget "krui-ui"
Assert-PackageExcludedFromTree -Package "krui" -Edges "normal,no-proc-macro" -InvertedTarget "krui-compiler"
Assert-PackageExcludedFromTree -Package "krui" -Edges "normal,no-proc-macro" -InvertedTarget "krui-preview"
Assert-PackageExcludedFromTree -Package "krui" -Edges "normal,no-proc-macro" -InvertedTarget "lightningcss"
Assert-PackageExcludedFromTree -Package "krui-android-ffi" -Edges "normal,no-proc-macro" -InvertedTarget "krui-compiler"
Assert-PackageExcludedFromTree -Package "krui-android-ffi" -Edges "normal,no-proc-macro" -InvertedTarget "krui-preview"
Assert-PackageExcludedFromTree -Package "krui-android-ffi" -Edges "normal,no-proc-macro" -InvertedTarget "lightningcss"
Assert-PackageExcludedFromTree -Package "krui-core" -Edges "normal" -InvertedTarget "krui-patterns"
Assert-PackagePresentInTree -Package "krui" -Features "preview" -Edges "normal,no-proc-macro" -InvertedTarget "krui-compiler"
Assert-PackagePresentInTree -Package "krui" -Features "preview" -Edges "normal,no-proc-macro" -InvertedTarget "krui-preview"
Write-Host "  -> Dependency graph check PASSED (release excludes krui-compiler/krui-preview/lightningcss; preview includes compiler+preview; krui-core independent of krui-patterns)." -ForegroundColor Green

# 3. Controlled Release Benchmark (`krui-bench`: 30 warmup + 300 measured frames on TinySkia & Wgpu, p50/p99 <= 8,333us)
Write-Host "`n[3/6] Running Controlled Release Benchmark (cargo run --release --bin krui-bench)..." -ForegroundColor Yellow
$benchLines = & cargo run --release --quiet --bin krui-bench
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] Controlled release benchmark (krui-bench) failed budget or relayout invariants!"
    exit 1
}
$benchText = ($benchLines | Out-String)
Write-Host $benchText.TrimEnd()
foreach ($requiredBackend in @("TinySkia", "Wgpu")) {
    if ($benchText -notmatch "\[$requiredBackend\s*\]\s+cold_1st=\s*\d+us\s*\|\s*warm_1st=\s*\d+us\s*\|\s*p50=\s*(\d+)us\s*\|\s*p99=\s*(\d+)us\s*\|\s*max=\s*\d+us\s*\|\s*anim_relayouts=(\d+)") {
        Write-Error "[Probe FAILED] Benchmark output missing valid measurement line for backend '$requiredBackend'!"
        exit 1
    }
    $p50 = [int]$Matches[1]
    $p99 = [int]$Matches[2]
    $relayouts = [int]$Matches[3]
    if ($p50 -gt 8333 -or $p99 -gt 8333 -or $relayouts -ne 0) {
        Write-Error "[Probe FAILED] '$requiredBackend' violated 120 FPS gate: p50=${p50}us, p99=${p99}us (limit 8333us), anim_relayouts=${relayouts}!"
        exit 1
    }
}
Write-Host "  -> Controlled release benchmark (krui-bench) PASSED (TinySkia & Wgpu p50/p99 <= 8,333us, 0 anim relayouts)." -ForegroundColor Green

Write-Host "`n[3b/6] Running Strict 144Hz+ Release Stress Benchmarks (krui-bench --suite stress)..." -ForegroundColor Yellow
$stressLines = & cargo run --release --quiet --bin krui-bench -- --suite stress
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] Release stress benchmarks (krui-bench --suite stress) violated 144Hz+ budgets or invariants!"
    exit 1
}
$stressText = ($stressLines | Out-String)
Write-Host $stressText.TrimEnd()
foreach ($wl in @("sparse_2500_interaction", "virtual_list_10k_scroll", "resize_2500_drag", "excel_grid_1000x20")) {
    if ($stressText -notmatch $wl) {
        Write-Error "[Probe FAILED] Stress benchmark output missing workload '$wl'!"
        exit 1
    }
}
Write-Host "  -> 144Hz+ Release stress benchmarks PASSED (sparse/virtual/excel p99 <= 2,000us, resize p99 <= 4,000us, 0 invariant violations)." -ForegroundColor Green

# 4. Main Showcase Headless & 120Hz Budget Probe (`apps/showcase`)
Write-Host "`n[4/6] Probing Showcase App (`krui-showcase` --headless 120 frames)..." -ForegroundColor Yellow
$showcaseOut = (& cargo run --quiet -p krui-showcase --bin krui-showcase -- --headless | Out-String)
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] Showcase headless verification failed!"
    exit 1
}
Write-Host $showcaseOut.TrimEnd()
if ($showcaseOut -notmatch "120(-frame|-Frame| frames)") {
    Write-Error "[Probe FAILED] krui-showcase did not confirm 120-frame headless execution in output:`n$showcaseOut"
    exit 1
}

# 5. Probe Web DOM Runtime Tests (`krui-showcase-wasm` + `krui-web`)
Write-Host "`n[5/6] Probing Web DOM Runtime Tests (krui-showcase-wasm & krui-web)..." -ForegroundColor Yellow
cargo test -p krui-showcase --no-default-features --features web-dom --bin krui-showcase-wasm --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] krui-showcase-wasm (--features web-dom) tests failed!"
    exit 1
}
cargo test -p krui-web --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Error "[Probe FAILED] krui-web tests failed!"
    exit 1
}

# 6. Optional Standalone ArchGate Architecture & Signal Scan (Default ON when installed; disable via -SkipArchgate or KRUI_ARCHGATE=0|off|false)
Write-Host "`n[6/6] Running Optional Standalone ArchGate Scan (diff scope, zero repo writes)..." -ForegroundColor Yellow
$archgateEnv = if ($null -ne $env:KRUI_ARCHGATE) { $env:KRUI_ARCHGATE.Trim().ToLowerInvariant() } else { "" }
$archgateDisabled = $SkipArchgate -or ($archgateEnv -in @("0", "false", "off", "no"))
$archgateCmd = Get-Command archgate -ErrorAction SilentlyContinue
if ($archgateDisabled) {
    Write-Host "  -> [SKIPPED] ArchGate scan disabled for this run (-SkipArchgate / KRUI_ARCHGATE=$archgateEnv)." -ForegroundColor DarkGray
} elseif ($null -eq $archgateCmd) {
    Write-Host "  -> [SKIPPED] 'archgate' not found on PATH (KRui remains zero-dependency)." -ForegroundColor DarkGray
} else {
    $oldPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $scanOut = (& archgate scan . --diff --no-cache --format text 2>&1 | Out-String)
    $scanExit = $LASTEXITCODE
    $ErrorActionPreference = $oldPref
    if (-not [string]::IsNullOrWhiteSpace($scanOut)) {
        Write-Host $scanOut.TrimEnd()
    }
    if ($scanExit -ne 0) {
        Write-Error "[Probe FAILED] archgate scan --diff detected boundary violations (exit $scanExit)! Fix the reported file:line issues and re-run."
        exit 1
    }
    if ($scanOut -match "status=issues") {
        Write-Host "  -> [INFO] archgate scan reported non-blocking audit coordinates above; review & self-repair changed files before Compose." -ForegroundColor Yellow
    } else {
        Write-Host "  -> Standalone archgate scan PASSED (boundary=0, zero repo writes)." -ForegroundColor Green
    }
}

Write-Host "`n==================================================================" -ForegroundColor Cyan
Write-Host " [KRui Harness2 Probe] ALL GATES PASSED SUCCESSFULLY!" -ForegroundColor Green
Write-Host "==================================================================" -ForegroundColor Cyan
