param(
    [switch]$SkipUpx,
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Push-Location $Root

try {
    if (-not $SkipTests) {
        Write-Host "==> Running workspace unit tests..." -ForegroundColor Cyan
        cargo test --workspace --no-fail-fast
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE" }
    }

    Write-Host "==> Building release workspace (20 crates, 18 binaries)..." -ForegroundColor Cyan
    cargo build --workspace --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit code $LASTEXITCODE" }

    $DistDir = Join-Path $Root "dist"
    $ToolsDir = Join-Path $DistDir "tools"
    New-Item -ItemType Directory -Force -Path $ToolsDir | Out-Null

    # Copy Hub to root dist\, all tool binaries to dist\tools\
    $HubSrc = Join-Path $Root "target\release\omnishell.exe"
    Copy-Item -Force $HubSrc (Join-Path $DistDir "omnishell.exe")

    $ToolNames = @(
        "omnishell-tray",
        "omnishell-search",
        "omnishell-panic",
        "omnishell-launcher",
        "omnishell-radial",
        "omnishell-files",
        "omnishell-taskmgr",
        "omnishell-notepad",
        "omnishell-calc",
        "omnishell-swazz",
        "omnishell-display",
        "omnishell-wallpaper",
        "omnishell-capture",
        "omnishell-photo",
        "omnishell-audio",
        "omnishell-winmgr",
        "omnishell-workspaces"
    )

    foreach ($name in $ToolNames) {
        $src = Join-Path $Root "target\release\$name.exe"
        if (-not (Test-Path $src)) {
            throw "Missing release binary: $src"
        }
        Copy-Item -Force $src (Join-Path $ToolsDir "$name.exe")
    }

    # Locate UPX (optional)
    $UpxPath = $null
    if (-not $SkipUpx) {
        $cmd = Get-Command upx -ErrorAction SilentlyContinue
        if ($cmd) {
            $UpxPath = $cmd.Source
        } else {
            $candidates = @(
                "$env:USERPROFILE\scoop\shims\upx.exe",
                "$env:USERPROFILE\.local\bin\upx.exe",
                "C:\ProgramData\chocolatey\bin\upx.exe",
                "C:\Tools\upx\upx.exe"
            )
            foreach ($c in $candidates) {
                if (Test-Path $c) { $UpxPath = $c; break }
            }
        }
    }

    $AllBins = @((Join-Path $DistDir "omnishell.exe")) + ($ToolNames | ForEach-Object { Join-Path $ToolsDir "$_.exe" })
    if ($UpxPath) {
        Write-Host "==> Compressing binaries with UPX ($UpxPath)..." -ForegroundColor Cyan
        foreach ($bin in $AllBins) {
            & $UpxPath --best --lzma --quiet --force $bin | Out-Null
            if ($LASTEXITCODE -ne 0) {
                Write-Warning "UPX returned $LASTEXITCODE for $bin (continuing)"
            }
        }
    } else {
        Write-Warning "UPX not found; leaving binaries uncompressed (strip + fat LTO + opt-level=z applied)."
    }

    Write-Host "==> Running OMNISHELL_TEST_MODE=1 smoke tests..." -ForegroundColor Cyan
    $env:OMNISHELL_TEST_MODE = "1"
    $TotalBytes = 0
    $Report = foreach ($bin in $AllBins) {
        $p = Start-Process -FilePath $bin -NoNewWindow -PassThru -Wait
        if ($p.ExitCode -ne 0) {
            throw "Smoke test FAILED ($($p.ExitCode)): $bin"
        }
        $fi = Get-Item $bin
        $TotalBytes += $fi.Length
        [PSCustomObject]@{
            Binary = if ($fi.Directory.Name -eq "tools") { "tools\$($fi.Name)" } else { $fi.Name }
            SizeKB = [math]::Round($fi.Length / 1KB, 1)
            Bytes  = $fi.Length
            Status = "OK (0)"
        }
    }
    Remove-Item Env:\OMNISHELL_TEST_MODE -ErrorAction SilentlyContinue

    $Report | Format-Table -AutoSize
    Write-Host ("Total suite size: {0:N0} bytes ({1:N2} MB) across {2} binaries" -f $TotalBytes, ($TotalBytes / 1MB), $AllBins.Count) -ForegroundColor Green
}
finally {
    Pop-Location
}
