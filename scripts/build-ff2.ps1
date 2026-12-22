#Requires -Version 5.1
<#
.SYNOPSIS
    Build the Fish Fillets 2 solver (ff2/rust, `ff2solve`) for this machine and
    run its tests. With -Pgo also a second program, optimized with a profile of
    its own searches: ff2\rust\target\pgo\ff2solve.exe.

    Run from anywhere:  scripts\build-ff2.ps1 -Pgo

.PARAMETER Pgo
    Profile-guided optimization. Measured on a Snapdragon X Elite: searches by
    layers take about 14 % less time, A* about 4 %. Takes a minute and needs the
    rooms in ff2\levels (python ff2\tools\extract_levels.py) and the rustup
    component llvm-tools. After a change of the code, build it anew.
.PARAMETER NoTest
    Build only.
#>
param(
    [switch]$Pgo,
    [switch]$NoTest
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$rustDir = Join-Path $repoRoot "ff2\rust"
. (Join-Path $PSScriptRoot "lib\common.ps1")

function Invoke-Cargo {
    # cargo reports its progress on stderr, which must not trip ErrorActionPreference=Stop.
    param([string[]]$Arguments, [string]$Flags)
    $before = $env:RUSTFLAGS
    $env:RUSTFLAGS = $Flags
    $ErrorActionPreference = "Continue"
    try { & cargo @Arguments | Out-Host } finally { $env:RUSTFLAGS = $before }
    if ($LASTEXITCODE -ne 0) { Write-ErrLine "cargo $($Arguments -join ' ') failed."; exit 1 }
}

Push-Location $rustDir   # rust-toolchain.toml applies only from inside ff2/rust
try {
    Write-Step "Building ff2solve"
    Invoke-Cargo @("build", "--release") $env:RUSTFLAGS
    Write-Ok "Built: $(Join-Path $rustDir 'target\release\ff2solve.exe')"

    if (-not $NoTest) {
        Write-Step "Running the tests"
        Invoke-Cargo @("test", "--release", "--", "--quiet") $env:RUSTFLAGS
        Write-Ok "Tests passed."
    }

    if ($Pgo) {
        if (-not (Test-Path (Join-Path $repoRoot "ff2\levels\map.json"))) {
            Write-ErrLine "No rooms in ff2\levels. Run: python ff2\tools\extract_levels.py"
            exit 1
        }
        $triple = ((& rustc -vV) -match "^host: ") -replace "^host: ", ""
        $merge = Join-Path (& rustc --print sysroot) "lib\rustlib\$triple\bin\llvm-profdata.exe"
        if (-not (Test-Path $merge)) {
            Write-ErrLine "llvm-profdata is missing. Run in ff2\rust: rustup component add llvm-tools"
            exit 1
        }
        $work = Join-Path $rustDir "target\pgo"
        $raw = Join-Path $work "raw"
        if (Test-Path $raw) { Remove-Item -Recurse -Force $raw }
        New-Item -ItemType Directory -Force $raw | Out-Null

        # With link.exe the profiles cannot be read back ("symbol name is empty").
        Write-Step "Building ff2solve that counts what it does"
        Invoke-Cargo @("build", "--release", "--target", $triple, "--target-dir", (Join-Path $work "count")) `
            "-Cprofile-generate=$raw -Clinker=rust-lld"
        $counting = Join-Path $work "count\$triple\release\ff2solve.exe"

        # One thread each: more of them would fight for the counters and hardly get anywhere.
        Write-Step "Searching some small rooms with it"
        $runs = foreach ($room in 16, 35, 44, 45, 86, 93) {
            foreach ($layers in $false, $true) {
                $list = @("solve", "$room", "--again", "--no-record", "--quiet", "--threads", "1", "--time", "10")
                if ($layers) { $list += "--layers" }
                Start-Process $counting -ArgumentList $list -PassThru -WindowStyle Hidden
            }
        }
        $runs | Wait-Process
        $profileData = Join-Path $work "ff2solve.profdata"
        $files = Get-ChildItem $raw -Filter *.profraw | Where-Object Length -gt 0 | ForEach-Object FullName
        & $merge merge -o $profileData $files
        if ($LASTEXITCODE -ne 0) { Write-ErrLine "The profiles could not be merged."; exit 1 }

        Write-Step "Building ff2solve with the profile"
        Invoke-Cargo @("build", "--release", "--target", $triple, "--target-dir", (Join-Path $work "use")) `
            "-Cprofile-use=$profileData"
        $exe = Join-Path $work "ff2solve.exe"
        Copy-Item (Join-Path $work "use\$triple\release\ff2solve.exe") $exe -Force
        & $exe verify --quiet | Select-Object -Last 1 | ForEach-Object { Write-Info $_ }
        if ($LASTEXITCODE -ne 0) { Write-ErrLine "The program failed to verify the solutions."; exit 1 }
        Write-Ok "Built: $exe"
    }
}
finally {
    Pop-Location
}
exit 0
