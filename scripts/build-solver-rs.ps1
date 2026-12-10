#Requires -Version 5.1
<#
.SYNOPSIS
    Build the Rust port of the Fish Fillets solver (solver/rust, `ffsolve-rs`)
    for one or all targets, then verify it: the test suite and a
    `ffsolve-rs verify --all` smoke test against the recorded solutions.

    Run from the repository root:  scripts\build-solver-rs.ps1

.PARAMETER Target
    win-arm64 | win-x64 | linux-x64 | linux-arm64 | all (default: this
    machine's, e.g. win-arm64). win-x64 runs its tests too on an ARM64 machine
    (under emulation). Linux targets are cross-compiled with cargo-zigbuild
    against glibc 2.28 and never run here.
.PARAMETER NoVerify
    Build only: skip the tests and the smoke test.
.PARAMETER KnownBugs
    Run only the known-bug tests (ignored trials, the C# suite's
    [TestCategory("KnownBug")]) - checks pinned to open findings, expected to
    FAIL until each fix lands. The normal run skips them.

.NOTES
    Needs Rust (rustup; solver/rust/rust-toolchain.toml pins the version and
    the four targets, rustup installs them on first use) and, on Windows, the
    MSVC build tools for each Windows target. Linux targets also need zig and
    cargo-zigbuild:  winget install zig.zig ; cargo install cargo-zigbuild
#>
param(
    [ValidateSet("win-arm64", "win-x64", "linux-x64", "linux-arm64", "all")]
    [string]$Target,
    [switch]$NoVerify,
    [switch]$KnownBugs
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$rustDir = Join-Path $repoRoot "solver\rust"
. (Join-Path $PSScriptRoot "lib\common.ps1")

$triples = [ordered]@{
    "win-arm64"   = "aarch64-pc-windows-msvc"
    "win-x64"     = "x86_64-pc-windows-msvc"
    "linux-x64"   = "x86_64-unknown-linux-gnu"
    "linux-arm64" = "aarch64-unknown-linux-gnu"
}

# Oldest glibc the Linux binaries must load on (cargo-zigbuild's ".2.28" suffix).
$glibc = "2.28"

# rustup installs cargo into ~/.cargo/bin, which a fresh shell may not have on PATH.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $HOME ".cargo\bin"
    if (Test-Path (Join-Path $cargoBin "cargo.exe")) {
        Write-Info "Adding $cargoBin to PATH"
        $env:PATH = "$cargoBin;$env:PATH"
    }
    else {
        Write-ErrLine "cargo not found. Install Rust: winget install Rustlang.Rustup"
        exit 1
    }
}

if (-not $Target) {
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
    $os = if ($IsLinux) { "linux" } else { "win" }
    $Target = "$os-$arch"
    if (-not $triples.Contains($Target)) {
        Write-ErrLine "No default target for this machine ($Target); pass -Target."
        exit 1
    }
}

$targets = if ($Target -eq "all") { @($triples.Keys) } else { @($Target) }

# Builds (and, where it can run here, verifies) one target. Returns a summary
# row; never throws for a target-level failure, so -Target all reports them all.
# Native output goes to Out-Host so it is shown rather than returned with the row.
function Invoke-Target {
    param([string]$Name)

    $triple = $triples[$Name]
    $linuxTarget = $Name -like "linux-*"
    $exeName = if ($linuxTarget) { "ffsolve-rs" } else { "ffsolve-rs.exe" }
    $exe = Join-Path $rustDir "target\$triple\release\$exeName"
    $row = [pscustomobject]@{ Target = $Name; Status = "failed"; Binary = $exe }

    if ($linuxTarget) {
        $missing = @()
        if (-not (Find-Tool "zig")) { $missing += "zig            winget install zig.zig" }
        if (-not (Find-Tool "cargo-zigbuild")) { $missing += "cargo-zigbuild cargo install cargo-zigbuild" }
        if ($missing.Count -gt 0) {
            Write-ErrLine "$Name needs zig and cargo-zigbuild to cross-compile. Install, open a new terminal, re-run:"
            foreach ($line in $missing) { Write-Info "    $line" }
            $row.Status = "failed (tools missing)"
            return $row
        }

        Write-Step "Cross-compiling ffsolve-rs for $Name ($triple, glibc $glibc)"
        cargo zigbuild --release --target "$triple.$glibc" | Out-Host
        if ($LASTEXITCODE -ne 0) { Write-ErrLine "$Name build failed."; return $row }
        Write-Ok "Built: $exe"
        Write-Info "Linux binaries cannot run on this machine; no tests for $Name."
        $row.Status = "built (not run)"
        return $row
    }

    Write-Step "Building ffsolve-rs for $Name ($triple)"
    cargo build --release --target $triple | Out-Host
    if ($LASTEXITCODE -ne 0) { Write-ErrLine "$Name build failed."; return $row }
    Write-Ok "Built: $exe"
    $row.Status = "built"

    if ($NoVerify) { return $row }

    if ($KnownBugs) {
        # Known-bug cases are ignored trials; --ignored runs exactly those. --no-fail-fast so
        # an expected failure in one test binary does not hide the known bugs of the others.
        Write-Step "Running the known-bug tests for $Name (failures here are the open findings)"
        cargo test --release --target $triple --no-fail-fast -- --ignored | Out-Host
        if ($LASTEXITCODE -ne 0) {
            Write-WarnLine "Some known bugs are still open (expected until fixed)."
            $row.Status = "known bugs open"
            return $row
        }
        Write-Ok "Every known-bug test passes - remove the fixed known-bug entries from the level files."
        $row.Status = "known bugs fixed"
        return $row
    }

    Write-Step "Running the test suite for $Name"
    cargo test --release --target $triple -- --quiet | Out-Host
    if ($LASTEXITCODE -ne 0) { Write-ErrLine "$Name tests FAILED."; $row.Status = "tests failed"; return $row }
    Write-Ok "Tests passed."
    $row.Status = "tests passed"

    # Smoke-test the built binary itself against every recorded solution. Until
    # the verify command is ported (wave 1b), the binary answers exit code 2 and
    # "unknown command" - that is a skip, not a failure.
    Write-Step "Smoke-testing $exeName verify --all"
    # Native stderr through 2>&1 must not trip ErrorActionPreference=Stop (PS 5.1).
    $ErrorActionPreference = "Continue"
    $output = & $exe verify --all 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $ErrorActionPreference = "Stop"
    if ($code -eq 2 -and ($output -match "unknown command")) {
        Write-WarnLine "verify is not implemented yet - smoke test skipped."
        return $row
    }
    $output | Select-Object -Last 1 | ForEach-Object { Write-Info $_ }
    if ($code -ne 0) { Write-ErrLine "The binary failed verification (exit $code)."; $row.Status = "verify failed"; return $row }
    Write-Ok "Binary verified."
    $row.Status = "verified"
    return $row
}

$failed = $false
$rows = @()
Push-Location $rustDir   # rust-toolchain.toml applies only from inside solver/rust
try {
    foreach ($name in $targets) {
        $row = Invoke-Target -Name $name
        $rows += $row
        if ($row.Status -match "fail|open") { $failed = $true }
    }
}
finally {
    Pop-Location
}

Write-Step "Summary"
foreach ($row in $rows) {
    $line = "{0,-12} {1,-24} {2}" -f $row.Target, $row.Status, $row.Binary
    if ($row.Status -match "fail|open") { Write-ErrLine $line } else { Write-Ok $line }
}

if ($failed) { exit 1 }
exit 0
