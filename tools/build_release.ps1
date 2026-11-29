param(
    [ValidateSet('desktop', 'wasm', 'all')]
    [string]$Target = 'all',
    [string]$Package = 'krui-showcase',
    [string]$Bin = 'krui-showcase',
    [switch]$SkipVerify
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($env:PYTHON3)) {
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $localPy = Join-Path $env:LOCALAPPDATA 'Python\bin\python3.exe'
        if (Test-Path -LiteralPath $localPy) {
            $env:PYTHON3 = $localPy
        }
    }
    if ([string]::IsNullOrWhiteSpace($env:PYTHON3)) {
        $pyCmd = Get-Command python3 -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($pyCmd) {
            $env:PYTHON3 = $pyCmd.Source
        } elseif (Get-Command py -ErrorAction SilentlyContinue) {
            $env:PYTHON3 = (& py -c 'import sys; print(sys.executable)' | Out-String).Trim()
        }
    }
}

function Strip-VerbatimPrefix {
    param([string]$PathValue)
    if ([string]::IsNullOrWhiteSpace($PathValue)) {
        return ''
    }
    if ($PathValue.StartsWith('\\?\UNC\')) {
        return '\\' + $PathValue.Substring(8)
    }
    if ($PathValue.StartsWith('\\?\')) {
        return $PathValue.Substring(4)
    }
    return $PathValue
}

function Add-RemapVariants {
    param(
        [System.Collections.Generic.List[string]]$Flags,
        [string]$SourcePath,
        [string]$RemapTarget
    )
    $clean = (Strip-VerbatimPrefix $SourcePath).TrimEnd('\', '/')
    if ([string]::IsNullOrWhiteSpace($clean)) {
        return
    }
    $variants = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    [void]$variants.Add($clean)
    if ($clean -match '^([A-Za-z]):(.*)$') {
        $drive = $Matches[1]
        $rest = $Matches[2]
        foreach ($d in @($drive.ToLowerInvariant(), $drive.ToUpperInvariant())) {
            $base = "${d}:${rest}"
            [void]$variants.Add($base)
            [void]$variants.Add("\\?\$base")
            [void]$variants.Add($base.Replace('\', '/'))
        }
    } else {
        [void]$variants.Add("\\?\$clean")
    }
    foreach ($v in $variants) {
        $Flags.Add("--remap-path-prefix=$v=$RemapTarget")
    }
}

function Build-EncodedRustflags {
    param(
        [string]$RepoRoot,
        [string]$CargoHome,
        [string]$RustupHome,
        [string]$UserHome,
        [bool]$StaticCrtMsvc
    )
    $flags = [System.Collections.Generic.List[string]]::new()
    if ($StaticCrtMsvc) {
        $flags.Add('-C')
        $flags.Add('target-feature=+crt-static')
    }
    # Apply broader home prefix first and more-specific repo/cargo prefixes later.
    Add-RemapVariants -Flags $flags -SourcePath $UserHome -RemapTarget '/home'
    Add-RemapVariants -Flags $flags -SourcePath $RustupHome -RemapTarget '/rustup'
    Add-RemapVariants -Flags $flags -SourcePath $CargoHome -RemapTarget '/cargo'
    Add-RemapVariants -Flags $flags -SourcePath $RepoRoot -RemapTarget '/krui'
    return ($flags -join ([char]0x1f))
}

function Find-CargoBinTool {
    param(
        [string]$ToolName,
        [string]$CargoHome
    )
    $cmd = Get-Command $ToolName -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) {
        return $cmd.Source
    }
    $exeName = if ($IsWindows -or $env:OS -eq 'Windows_NT') { "$ToolName.exe" } else { $ToolName }
    $candidate = Join-Path (Join-Path $CargoHome 'bin') $exeName
    if (Test-Path -LiteralPath $candidate) {
        return $candidate
    }
    return $null
}

function Invoke-WithEncodedRustflags {
    param(
        [string]$EncodedFlags,
        [scriptblock]$Action
    )
    $hadEncoded = Test-Path Env:CARGO_ENCODED_RUSTFLAGS
    $oldEncoded = $env:CARGO_ENCODED_RUSTFLAGS
    $hadRustflags = Test-Path Env:RUSTFLAGS
    $oldRustflags = $env:RUSTFLAGS
    try {
        if ($hadRustflags) {
            Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $EncodedFlags
        & $Action
    } finally {
        if ($hadEncoded) {
            $env:CARGO_ENCODED_RUSTFLAGS = $oldEncoded
        } else {
            Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
        }
        if ($hadRustflags) {
            $env:RUSTFLAGS = $oldRustflags
        } else {
            Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        }
    }
}

function Count-Utf8NeedleMatches {
    param(
        [string]$Latin1Haystack,
        [string]$Needle
    )
    if ([string]::IsNullOrEmpty($Needle)) {
        return 0
    }
    $needleBytes = [System.Text.Encoding]::UTF8.GetBytes($Needle)
    $latin1Needle = [System.Text.Encoding]::Latin1.GetString($needleBytes)
    $count = 0
    $idx = 0
    while ($true) {
        $hit = $Latin1Haystack.IndexOf($latin1Needle, $idx, [System.StringComparison]::Ordinal)
        if ($hit -lt 0) {
            break
        }
        $count++
        $idx = $hit + [Math]::Max(1, $latin1Needle.Length)
    }
    return $count
}

function Get-CompressedByteSize {
    param(
        [byte[]]$Bytes,
        [ValidateSet('gzip', 'brotli')]
        [string]$Algorithm
    )
    $ms = [System.IO.MemoryStream]::new()
    try {
        $level = [System.IO.Compression.CompressionLevel]::Optimal
        if ([Enum]::IsDefined([System.IO.Compression.CompressionLevel], 'SmallestSize')) {
            $level = [System.IO.Compression.CompressionLevel]::SmallestSize
        }
        if ($Algorithm -eq 'gzip') {
            $stream = [System.IO.Compression.GZipStream]::new($ms, $level, $true)
        } else {
            $stream = [System.IO.Compression.BrotliStream]::new($ms, $level, $true)
        }
        try {
            $stream.Write($Bytes, 0, $Bytes.Length)
        } finally {
            $stream.Dispose()
        }
        return $ms.Length
    } finally {
        $ms.Dispose()
    }
}

function Test-BinaryHygiene {
    param(
        [string]$ArtifactPath,
        [string]$RepoRoot,
        [string]$UserName,
        [bool]$ReportCompressedSizes
    )
    if (-not (Test-Path -LiteralPath $ArtifactPath)) {
        throw "Release artifact missing for hygiene check: $ArtifactPath"
    }
    $bytes = [System.IO.File]::ReadAllBytes($ArtifactPath)
    $haystack = [System.Text.Encoding]::Latin1.GetString($bytes)

    $checks = [System.Collections.Generic.List[object]]::new()
    if (-not [string]::IsNullOrWhiteSpace($UserName) -and $UserName.Length -ge 3) {
        $checks.Add(@{ Label = 'username'; Needle = $UserName })
    }
    $checks.Add(@{ Label = 'repo_root (native)'; Needle = $RepoRoot })
    $repoSlash = $RepoRoot.Replace('\', '/')
    if ($repoSlash -ne $RepoRoot) {
        $checks.Add(@{ Label = 'repo_root (slash)'; Needle = $repoSlash })
    }
    $checks.Add(@{ Label = '.cargo\registry'; Needle = '.cargo\registry' })
    $checks.Add(@{ Label = '.cargo/registry'; Needle = '.cargo/registry' })
    $checks.Add(@{ Label = 'css_comments (/* )'; Needle = '/* ' })

    Write-Host "`n[Hygiene] $ArtifactPath ($($bytes.Length) B)" -ForegroundColor Cyan
    if ($ReportCompressedSizes) {
        $gz = Get-CompressedByteSize -Bytes $bytes -Algorithm gzip
        $br = Get-CompressedByteSize -Bytes $bytes -Algorithm brotli
        Write-Host ("  -> sizes: raw={0:N0} B | gzip={1:N0} B | brotli={2:N0} B" -f $bytes.Length, $gz, $br) -ForegroundColor Gray
    }

    $failed = $false
    foreach ($c in $checks) {
        $hits = Count-Utf8NeedleMatches -Latin1Haystack $haystack -Needle $c.Needle
        $status = if ($hits -eq 0) { 'PASS' } else { 'FAIL' }
        $color = if ($hits -eq 0) { 'Green' } else { 'Red' }
        Write-Host ("  -> [{0}] {1}: {2}" -f $status, $c.Label, $hits) -ForegroundColor $color
        if ($hits -gt 0) {
            $failed = $true
        }
    }
    if ($failed) {
        throw "Release binary hygiene check failed for $ArtifactPath"
    }
}

$repoRoot = Strip-VerbatimPrefix (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$userHome = if (-not [string]::IsNullOrWhiteSpace($HOME)) {
    Strip-VerbatimPrefix $HOME
} elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
    Strip-VerbatimPrefix $env:USERPROFILE
} else {
    ''
}
$cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
    Strip-VerbatimPrefix $env:CARGO_HOME
} elseif (-not [string]::IsNullOrWhiteSpace($userHome)) {
    Join-Path $userHome '.cargo'
} else {
    ''
}
$rustupHome = if (-not [string]::IsNullOrWhiteSpace($env:RUSTUP_HOME)) {
    Strip-VerbatimPrefix $env:RUSTUP_HOME
} elseif (-not [string]::IsNullOrWhiteSpace($userHome)) {
    Join-Path $userHome '.rustup'
} else {
    ''
}
$userName = if (-not [string]::IsNullOrWhiteSpace($env:USERNAME)) {
    $env:USERNAME
} elseif (-not [string]::IsNullOrWhiteSpace($env:USER)) {
    $env:USER
} elseif (-not [string]::IsNullOrWhiteSpace($userHome)) {
    Split-Path -Leaf $userHome
} else {
    ''
}

$isWinHost = $IsWindows -or $env:OS -eq 'Windows_NT'
$builtArtifacts = [System.Collections.Generic.List[hashtable]]::new()

Push-Location $repoRoot
try {
    if ($Target -in @('desktop', 'all')) {
        Write-Host "`n[1] Building hardened release desktop binary ($Package :: $Bin)..." -ForegroundColor Yellow
        $desktopFlags = Build-EncodedRustflags `
            -RepoRoot $repoRoot `
            -CargoHome $cargoHome `
            -RustupHome $rustupHome `
            -UserHome $userHome `
            -StaticCrtMsvc:$isWinHost
        Invoke-WithEncodedRustflags -EncodedFlags $desktopFlags -Action {
            cargo build --release -p $Package --bin $Bin
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --release -p $Package --bin $Bin failed with exit code $LASTEXITCODE"
            }
        }
        $exeName = if ($isWinHost) { "$Bin.exe" } else { $Bin }
        $desktopPath = Join-Path $repoRoot "target/release/$exeName"
        $builtArtifacts.Add(@{ Path = $desktopPath; IsWasm = $false })
    }

    if ($Target -in @('wasm', 'all')) {
        Write-Host "`n[2] Building hardened wasm-release binary (krui-showcase-wasm)..." -ForegroundColor Yellow
        $wasmFlags = Build-EncodedRustflags `
            -RepoRoot $repoRoot `
            -CargoHome $cargoHome `
            -RustupHome $rustupHome `
            -UserHome $userHome `
            -StaticCrtMsvc:$false
        Invoke-WithEncodedRustflags -EncodedFlags $wasmFlags -Action {
            cargo build --profile wasm-release --target wasm32-unknown-unknown --no-default-features --features web-dom,web-gpu-3d -p krui-showcase --bin krui-showcase-wasm
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build wasm-release failed with exit code $LASTEXITCODE"
            }
        }

        $wasmBindgen = Find-CargoBinTool -ToolName 'wasm-bindgen' -CargoHome $cargoHome
        if (-not $wasmBindgen) {
            throw 'wasm-bindgen binary not found on PATH or CARGO_HOME/bin'
        }
        $rawWasm = Join-Path $repoRoot 'target/wasm32-unknown-unknown/wasm-release/krui-showcase-wasm.wasm'
        $pkgDir = Join-Path $repoRoot 'web/pkg'
        & $wasmBindgen --target web --out-name krui_showcase_wasm --out-dir $pkgDir $rawWasm
        if ($LASTEXITCODE -ne 0) {
            throw "wasm-bindgen failed with exit code $LASTEXITCODE"
        }

        $wasmBg = Join-Path $pkgDir 'krui_showcase_wasm_bg.wasm'
        $wasmOpt = Find-CargoBinTool -ToolName 'wasm-opt' -CargoHome $cargoHome
        if ($wasmOpt) {
            $optHelp = (& $wasmOpt --help 2>&1 | Out-String)
            $optArgs = [System.Collections.Generic.List[string]]::new()
            $optArgs.Add('-Oz')
            foreach ($optFlag in @(
                    '--enable-bulk-memory-opt',
                    '--enable-nontrapping-float-to-int',
                    '--enable-sign-ext',
                    '--enable-mutable-globals',
                    '--strip-debug',
                    '--strip-producers'
                )) {
                if ($optHelp -match [regex]::Escape($optFlag)) {
                    $optArgs.Add($optFlag)
                }
            }
            $optArgs.Add($wasmBg)
            $optArgs.Add('-o')
            $optArgs.Add($wasmBg)
            Write-Host "  -> Running wasm-opt $($optArgs -join ' ')" -ForegroundColor DarkGray
            & $wasmOpt @optArgs
            if ($LASTEXITCODE -ne 0) {
                throw "wasm-opt failed with exit code $LASTEXITCODE"
            }
        } else {
            Write-Warning 'wasm-opt not found; skipping Binaryen optimization pass.'
        }

        $builtArtifacts.Add(@{ Path = $wasmBg; IsWasm = $true })
    }

    if (-not $SkipVerify) {
        foreach ($art in $builtArtifacts) {
            Test-BinaryHygiene `
                -ArtifactPath $art.Path `
                -RepoRoot $repoRoot `
                -UserName $userName `
                -ReportCompressedSizes:$art.IsWasm
        }
    }

    Write-Host "`n[KRui Release Hygiene Build] COMPLETED CLEANLY." -ForegroundColor Green
} finally {
    Pop-Location
}
