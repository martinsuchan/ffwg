#Requires -Version 5.1
<#
.SYNOPSIS
    Interleaved A/B benchmark of the C# solver (`ffsolve`) against its Rust port
    (`ffsolve-rs`): is Rust faster, is it leaner? Uses the method of
    solver/docs/027 ("How it was measured"): candidates run alternately
    (A, B, A, B, the starting one swapped every round), and each level reports
    the best and the median of all rounds, never two runs taken minutes apart.

    Run from the repository root:  scripts\compare-solvers.ps1

.PARAMETER Candidates
    Comma-separated, the first is the baseline of the ratios (default cs-jit,rs):
      cs-jit     dotnet solver/src/FishFillets.Cli/bin/Release/net11.0/ffsolve.dll
      cs-aot     the Native AOT exe of `scripts\build-solver.ps1 -Publish`
                 (skipped with a warning if missing or older than the sources)
      rs         solver/rust/target/<triple>/release/ffsolve-rs.exe
      rs-native  the same built with RUSTFLAGS=-C target-cpu=native into
                 solver/rust/target-native (built on demand)
.PARAMETER Mode
    suite (default)  `bench --suite --reps <Reps> --out <csv>` once per candidate
                     per round; k exp/s, B/state and the counts per level.
                     Neither CLI can bench a single suite level, so a round runs
                     the whole suite (or --quick) per candidate and -Levels only
                     filters the table.
    physics          `bench <level> --rounds <PhysicsRounds>`: M moves/s of the
                     physics replay, interleaved per level.
    long             one `solve <level> --memory <MemoryGB> --threads <Threads>
                     --no-record --quiet` per candidate (default society, 4 GB,
                     all cores, 1 round): states stored when memory ran out,
                     time, peak working set and private bytes of the process.
.PARAMETER Rounds
    Rounds of interleaved runs (default 6; 1 in -Mode long).
.PARAMETER Levels
    Levels to report. suite: a subset of start, wc, cannons, wreck, society,
    library. physics: any level with a recorded solution (default the suite's).
    long: default society.
.PARAMETER Quick
    start + cannons only (suite and physics).
.PARAMETER Threads
    Passed as --threads (default 1; all logical cores in -Mode long).
.PARAMETER Reps
    suite: --reps per process (default 1). The C# JIT build's single rep then
    includes its tier-up on the first level; -Reps 2 or more filters that out
    (best of the reps inside each process).
.PARAMETER PhysicsRounds
    physics: --rounds per bench (default 20000; C#'s default 200 is ~30 ms,
    mostly tier-0 JIT code).
.PARAMETER MemoryGB
    long: --memory, a number of GB or auto|max (default 4).
.PARAMETER Build
    Rebuild first: C# Release (`dotnet build`) and Rust release (and rs-native
    when selected). Without it, stale binaries only get a warning.
.PARAMETER Out
    Combined CSV of every run (default solver/rust/target/compare/
    compare-<mode>-<timestamp>.csv).

.EXAMPLE
    scripts\compare-solvers.ps1 -Build
    scripts\compare-solvers.ps1 -Threads 12 -Rounds 8
    scripts\compare-solvers.ps1 -Mode physics -Candidates cs-jit,cs-aot,rs,rs-native
    scripts\compare-solvers.ps1 -Mode long -MemoryGB 4

.NOTES
    Both CLIs turn Windows' EcoQoS off for themselves (PowerThrottling); the
    processes run at Normal priority, as a user would run them. Results are
    only comparable on one machine with one power plan: plug the laptop in and
    leave it alone while it runs (docs/027: a single suite cannot resolve
    differences under ~10 % here). On ARM64, x64 builds would run under
    emulation, so this script only runs this machine's native targets.
#>
param(
    [string[]]$Candidates = @("cs-jit", "rs"),
    [ValidateSet("suite", "physics", "long")]
    [string]$Mode = "suite",
    [int]$Rounds = 6,
    [string[]]$Levels,
    [switch]$Quick,
    [int]$Threads = 0,
    [int]$Reps = 1,
    [int]$PhysicsRounds = 20000,
    [string]$MemoryGB = "4",
    [switch]$Build,
    [string]$Out
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$solverDir = Join-Path $repoRoot "solver"
$rustDir = Join-Path $solverDir "rust"
. (Join-Path $PSScriptRoot "lib\common.ps1")

$inv = [System.Globalization.CultureInfo]::InvariantCulture
$suiteLevels = @("start", "wc", "cannons", "wreck", "society", "library")
$quickLevels = @("start", "cannons")

# "-Candidates a,b" arrives as one array; "-Candidates 'a,b'" as one string.
$Candidates = @($Candidates | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($Levels) { $Levels = @($Levels | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
$known = @("cs-jit", "cs-aot", "rs", "rs-native")
foreach ($c in $Candidates) {
    if ($known -notcontains $c) { Write-ErrLine "Unknown candidate '$c' (one of: $($known -join ', '))."; exit 2 }
}

if ($Mode -eq "long" -and -not $PSBoundParameters.ContainsKey("Rounds")) { $Rounds = 1 }
if ($Threads -le 0) { $Threads = if ($Mode -eq "long") { [Environment]::ProcessorCount } else { 1 } }

if (-not $Levels) {
    $Levels = switch ($Mode) {
        "long" { @("society") }
        default { if ($Quick) { $quickLevels } else { $suiteLevels } }
    }
}

if ($Mode -eq "suite") {
    $bad = @($Levels | Where-Object { $suiteLevels -notcontains $_ })
    if ($bad.Count -gt 0) { Write-ErrLine "Not in the bench suite: $($bad -join ', ') (suite: $($suiteLevels -join ', '))."; exit 2 }
    # The C# suite has only two sizes: --quick runs start + cannons.
    $Quick = @($Levels | Where-Object { $quickLevels -notcontains $_ }).Count -eq 0
}

# --- Machine ---------------------------------------------------------------

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
$rid = "win-$arch"
$triple = switch ($arch) {
    "arm64" { "aarch64-pc-windows-msvc" }
    "x64" { "x86_64-pc-windows-msvc" }
    default { Write-ErrLine "No Rust target for architecture $arch."; exit 1 }
}

Write-Step "Machine"
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
Write-Info ("CPU         {0}, {1} logical cores" -f $cpu, [Environment]::ProcessorCount)
$plan = (powercfg /getactivescheme 2>$null | Out-String).Trim()
if ($plan -match "\((.+)\)\s*$") { $plan = $Matches[1] }
Write-Info "Power plan  $plan"
$battery = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | Select-Object -First 1
if ($battery) {
    # BatteryStatus 2 = on AC power.
    if ($battery.BatteryStatus -eq 2) { Write-Info "Power       AC" }
    else { Write-WarnLine "Running on battery: expect lower and noisier numbers. Plug in." }
}
Write-Info ("OS          {0}" -f [Environment]::OSVersion.VersionString)
Write-Info "Priority    Normal (both CLIs disable EcoQoS themselves)"

# --- Candidates ------------------------------------------------------------

function Add-CargoToPath {
    if (Get-Command cargo -ErrorAction SilentlyContinue) { return }
    $cargoBin = Join-Path $HOME ".cargo\bin"
    if (-not (Test-Path (Join-Path $cargoBin "cargo.exe"))) {
        Write-ErrLine "cargo not found. Install Rust: winget install Rustlang.Rustup"
        exit 1
    }
    $env:PATH = "$cargoBin;$env:PATH"
}

function Get-Newest {
    param([string[]]$Paths, [string[]]$Include)
    $files = foreach ($p in $Paths) {
        if (Test-Path $p) {
            Get-ChildItem $p -Recurse -File -Include $Include |
                Where-Object { $_.FullName -notmatch "\\(bin|obj|target)\\" }
        }
    }
    ($files | Measure-Object -Property LastWriteTimeUtc -Maximum).Maximum
}

$csSources = Get-Newest -Paths @(
    (Join-Path $solverDir "src\FishFillets.Cli"),
    (Join-Path $solverDir "src\FishFillets.Physics"),
    (Join-Path $solverDir "src\FishFillets.Search")) -Include @("*.cs", "*.csproj")
# What goes into the binary: each crate's src/ and manifest, the workspace manifest and lock (not tests/).
$rsSources = Get-Newest -Paths @(Get-ChildItem (Join-Path $rustDir "crates") -Directory | ForEach-Object { Join-Path $_.FullName "src" }) -Include @("*.rs")
$rsManifests = @(Get-ChildItem (Join-Path $rustDir "crates") -Directory | ForEach-Object { Get-Item (Join-Path $_.FullName "Cargo.toml"), (Join-Path $_.FullName "build.rs") -ErrorAction SilentlyContinue }) +
    @(Get-Item (Join-Path $rustDir "Cargo.toml"), (Join-Path $rustDir "Cargo.lock") -ErrorAction SilentlyContinue)
foreach ($m in $rsManifests) { if ($m.LastWriteTimeUtc -gt $rsSources) { $rsSources = $m.LastWriteTimeUtc } }

function Test-Stale {
    param([string]$Exe, $Sources)
    (-not (Test-Path $Exe)) -or ((Get-Item $Exe).LastWriteTimeUtc -lt $Sources)
}

function Invoke-RustBuild {
    param([string]$TargetDir, [string]$RustFlags)
    Add-CargoToPath
    $saved = $env:RUSTFLAGS
    try {
        if ($RustFlags) { $env:RUSTFLAGS = $RustFlags } else { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
        Push-Location $rustDir
        $cargoArgs = @("build", "--release", "--target", $triple, "--bin", "ffsolve-rs")
        if ($TargetDir) { $cargoArgs += @("--target-dir", $TargetDir) }
        cargo @cargoArgs | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($TargetDir)" }
    }
    finally {
        Pop-Location
        if ($null -ne $saved) { $env:RUSTFLAGS = $saved } else { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
    }
}

$csDll = Join-Path $solverDir "src\FishFillets.Cli\bin\Release\net11.0\ffsolve.dll"
$csAot = Join-Path $solverDir "src\FishFillets.Cli\bin\Release\net11.0\$rid\publish\ffsolve.exe"
$rsExe = Join-Path $rustDir "target\$triple\release\ffsolve-rs.exe"
$rsNativeDir = Join-Path $rustDir "target-native"
$rsNativeExe = Join-Path $rsNativeDir "$triple\release\ffsolve-rs.exe"

if ($Build) {
    if ($Candidates -contains "cs-jit") {
        Write-Step "Building the C# solver (Release)"
        dotnet build (Join-Path $solverDir "src\FishFillets.Cli") -c Release | Out-Host
        if ($LASTEXITCODE -ne 0) { Write-ErrLine "dotnet build failed."; exit 1 }
    }
    if ($Candidates -contains "rs") {
        Write-Step "Building ffsolve-rs (release, $triple)"
        Invoke-RustBuild
    }
}

if ($Candidates -contains "rs-native" -and ($Build -or (Test-Stale $rsNativeExe $rsSources))) {
    Write-Step "Building ffsolve-rs with -C target-cpu=native (into target-native)"
    Invoke-RustBuild -TargetDir $rsNativeDir -RustFlags "-C target-cpu=native"
}

Write-Step "Candidates"
$cands = @()
foreach ($name in $Candidates) {
    switch ($name) {
        "cs-jit" {
            $dotnet = Find-Tool "dotnet"
            if (-not $dotnet) { Write-ErrLine "dotnet not found. Install the .NET 11 SDK."; exit 1 }
            if (-not (Test-Path $csDll)) { Write-ErrLine "cs-jit: $csDll missing. Run with -Build."; exit 1 }
            if (Test-Stale $csDll $csSources) { Write-WarnLine "cs-jit: ffsolve.dll is older than the C# sources (run with -Build)." }
            $cands += [pscustomobject]@{ Name = $name; Exe = $dotnet; Prefix = @($csDll); Path = $csDll }
        }
        "cs-aot" {
            if (Test-Stale $csAot $csSources) {
                Write-WarnLine "cs-aot skipped: $csAot is missing or older than the sources. Run scripts\build-solver.ps1 -Publish."
                continue
            }
            $cands += [pscustomobject]@{ Name = $name; Exe = $csAot; Prefix = @(); Path = $csAot }
        }
        "rs" {
            if (-not (Test-Path $rsExe)) { Write-ErrLine "rs: $rsExe missing. Run with -Build."; exit 1 }
            if (Test-Stale $rsExe $rsSources) { Write-WarnLine "rs: ffsolve-rs.exe is older than the Rust sources (run with -Build)." }
            $cands += [pscustomobject]@{ Name = $name; Exe = $rsExe; Prefix = @(); Path = $rsExe }
        }
        "rs-native" {
            $cands += [pscustomobject]@{ Name = $name; Exe = $rsNativeExe; Prefix = @(); Path = $rsNativeExe }
        }
    }
}
if ($cands.Count -lt 1) { Write-ErrLine "No candidate to run."; exit 1 }
foreach ($c in $cands) { Write-Info ("{0,-10} {1}" -f $c.Name, $c.Path) }

$compareDir = Join-Path $rustDir "target\compare"
$tmpDir = Join-Path $compareDir "tmp"
New-Item -ItemType Directory -Force $tmpDir | Out-Null
if (-not $Out) { $Out = Join-Path $compareDir ("compare-{0}-{1}.csv" -f $Mode, (Get-Date -Format "yyyyMMdd-HHmmss")) }

# --- Running ---------------------------------------------------------------

function ConvertTo-ArgString {
    param([string[]]$Items)
    ($Items | ForEach-Object { if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ } }) -join " "
}

# Runs one candidate to completion, polling its peak working set and peak
# pagefile-backed (private) bytes. Returns its stdout lines, exit code and wall time.
function Invoke-Candidate {
    param($Cand, [string[]]$CliArgs)
    $stdout = Join-Path $tmpDir "stdout.txt"
    $stderr = Join-Path $tmpDir "stderr.txt"
    $argString = ConvertTo-ArgString (@($Cand.Prefix) + $CliArgs)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $Cand.Exe -ArgumentList $argString -WorkingDirectory $repoRoot -NoNewWindow -PassThru `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    $null = $p.Handle  # keeps ExitCode readable after exit (Windows PowerShell)
    $peakWs = 0L; $peakPriv = 0L
    while (-not $p.WaitForExit(200)) {
        try {
            $p.Refresh()
            $peakWs = [Math]::Max($peakWs, $p.PeakWorkingSet64)
            $peakPriv = [Math]::Max($peakPriv, $p.PeakPagedMemorySize64)
        }
        catch { }
    }
    $p.WaitForExit()
    $sw.Stop()
    $lines = @(Get-Content $stdout -ErrorAction SilentlyContinue)
    $err = (Get-Content $stderr -Raw -ErrorAction SilentlyContinue)
    [pscustomobject]@{
        Lines = $lines; Error = $err; ExitCode = $p.ExitCode; Wall = $sw.Elapsed.TotalSeconds
        PeakWs = $peakWs; PeakPriv = $peakPriv
    }
}

function Assert-Ran {
    param($Run, $Cand, [int]$MaxExit = 0)
    if ($Run.ExitCode -gt $MaxExit) {
        Write-ErrLine "$($Cand.Name) failed (exit $($Run.ExitCode)):"
        $Run.Lines | Select-Object -Last 10 | ForEach-Object { Write-Info $_ }
        if ($Run.Error) { Write-Info $Run.Error.Trim() }
        throw "$($Cand.Name) failed"
    }
}

# Digits of a number printed with any group separator (N0 follows the current culture).
function ConvertFrom-Grouped { param([string]$Text) [long]($Text -replace "[^\d]", "") }

function Get-Order {
    param([int]$Round)
    $n = $cands.Count
    for ($i = 0; $i -lt $n; $i++) { $cands[($Round - 1 + $i) % $n] }
}

$rows = New-Object System.Collections.Generic.List[object]
function Add-Row { param([hashtable]$Values) $rows.Add([pscustomobject]$Values) }

$runs = $Rounds * $cands.Count * $(if ($Mode -eq "physics" -or $Mode -eq "long") { $Levels.Count } else { 1 })
Write-Step ("Running {0}: {1} round(s), {2} process run(s), threads {3}" -f $Mode, $Rounds, $runs, $Threads)

# The result line both CLIs print: '<status>: expanded N0, stored N0, f=F, S.S s' (N0 in the current culture).
$resultLine = '^(.+?): expanded ([\d\s,.\u00a0\u202f]+), stored ([\d\s,.\u00a0\u202f]+), f=(\d+), ([\d.,]+) s\s*$'

for ($round = 1; $round -le $Rounds; $round++) {
    $order = @(Get-Order $round)
    Write-Info ("round {0}/{1}: {2}" -f $round, $Rounds, (($order | ForEach-Object { $_.Name }) -join ", "))
    switch ($Mode) {
        "suite" {
            $slot = 0
            foreach ($c in $order) {
                $slot++
                $csv = Join-Path $tmpDir "suite.csv"
                Remove-Item $csv -ErrorAction SilentlyContinue
                $cliArgs = @("bench", "--suite", "--reps", "$Reps", "--threads", "$Threads", "--out", $csv)
                if ($Quick) { $cliArgs += "--quick" }
                $run = Invoke-Candidate $c $cliArgs
                Assert-Ran $run $c
                foreach ($line in Get-Content $csv) {
                    if ($line.Length -eq 0 -or $line.StartsWith("#") -or $line.StartsWith("level;")) { continue }
                    $f = $line.Split(";")
                    if ($Levels -notcontains $f[0]) { continue }
                    $expanded = [long]$f[1]; $seconds = [double]::Parse($f[3], $inv)
                    Add-Row @{
                        Mode = $Mode; Round = $round; Slot = $slot; Candidate = $c.Name; Level = $f[0]
                        Expanded = $expanded; Stored = [long]$f[2]; F = [int]$f[5]; Seconds = $seconds
                        Value = $(if ($seconds -gt 0) { $expanded / $seconds / 1000 } else { 0 })
                        BytesPerState = [double]::Parse($f[4], $inv); Status = ""; Wall = $run.Wall
                        PeakWs = 0; PeakPriv = 0
                    }
                }
            }
        }
        "physics" {
            foreach ($level in $Levels) {
                $slot = 0
                foreach ($c in $order) {
                    $slot++
                    $run = Invoke-Candidate $c @("bench", $level, "--rounds", "$PhysicsRounds")
                    Assert-Ran $run $c
                    $text = $run.Lines -join "`n"
                    if ($text -notmatch "throughput\s+([\d.,]+) M moves/s") { throw "$($c.Name): no throughput line for $level" }
                    $mps = [double]::Parse(($Matches[1] -replace ",", "."), $inv)
                    $moves = if ($text -match "= (\d+) moves") { [long]$Matches[1] } else { 0 }
                    $seconds = if ($text -match "elapsed\s+([\d.,]+) ms") { [double]::Parse(($Matches[1] -replace ",", "."), $inv) / 1000 } else { 0 }
                    Add-Row @{
                        Mode = $Mode; Round = $round; Slot = $slot; Candidate = $c.Name; Level = $level
                        Expanded = $moves; Stored = 0; F = 0; Seconds = $seconds; Value = $mps
                        BytesPerState = 0; Status = ""; Wall = $run.Wall; PeakWs = 0; PeakPriv = 0
                    }
                }
            }
        }
        "long" {
            foreach ($level in $Levels) {
                $slot = 0
                foreach ($c in $order) {
                    $slot++
                    $run = Invoke-Candidate $c @("solve", $level, "--memory", $MemoryGB, "--threads", "$Threads", "--no-record", "--quiet")
                    Assert-Ran $run $c -MaxExit 1  # 1 = not solved (a limit ended it)
                    $line = $run.Lines | Where-Object { $_ -match $resultLine } | Select-Object -First 1
                    if (-not $line) { throw "$($c.Name): no result line for $level" }
                    $null = $line -match $resultLine
                    $status = $Matches[1]; $expanded = ConvertFrom-Grouped $Matches[2]; $stored = ConvertFrom-Grouped $Matches[3]
                    $fv = [int]$Matches[4]; $seconds = [double]::Parse(($Matches[5] -replace ",", "."), $inv)
                    $limit = ($run.Lines | Where-Object { $_ -like "search *" } | Select-Object -First 1)
                    if ($limit -match "memory (.+)$") { Write-Info ("  {0,-10} {1}" -f $c.Name, $Matches[1]) }
                    Add-Row @{
                        Mode = $Mode; Round = $round; Slot = $slot; Candidate = $c.Name; Level = $level
                        Expanded = $expanded; Stored = $stored; F = $fv; Seconds = $seconds
                        Value = $(if ($run.Wall -gt 0) { $expanded / $run.Wall / 1000 } else { 0 })
                        BytesPerState = $(if ($stored -gt 0) { $run.PeakPriv / $stored } else { 0 })
                        Status = $status; Wall = $run.Wall; PeakWs = $run.PeakWs; PeakPriv = $run.PeakPriv
                    }
                }
            }
        }
    }
}

# --- Report ----------------------------------------------------------------

function Get-Median {
    param([double[]]$Values)
    $s = @($Values | Sort-Object)
    if ($s.Count -eq 0) { return 0 }
    if ($s.Count % 2 -eq 1) { return $s[[int][Math]::Floor($s.Count / 2)] }
    ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2
}

function Format-Ratio { param([double]$Value) if ($Value -gt 0) { $Value.ToString("F2", $inv) + "x" } else { "-" } }

$unit = if ($Mode -eq "physics") { "M moves/s" } else { "k exp/s" }
$baseline = $cands[0].Name
$checkFailed = $false
$geo = @{}
foreach ($c in $cands) { $geo[$c.Name] = @{ Best = 0.0; Median = 0.0; Bytes = 0.0; N = 0; NB = 0 } }

Write-Step ("Results ({0}; best = fastest run, ratios vs {1}: speed >1 = faster, B/state <1 = leaner)" -f $unit, $baseline)
foreach ($level in $Levels) {
    $levelRows = @($rows | Where-Object { $_.Level -eq $level })
    if ($levelRows.Count -eq 0) { continue }
    Write-Host ""
    Write-Host ("{0}  ({1} round(s))" -f $level, $Rounds) -ForegroundColor White

    if ($Mode -eq "long") {
        Write-Host ("  {0,-10} {1,-32} {2,14} {3,14} {4,5} {5,8} {6,9} {7,9} {8,9} {9,8} {10,7}" -f `
                "candidate", "end", "expanded", "stored", "f", "seconds", "k exp/s", "peak WS", "peak priv", "B/state", "stored x")
        $baseStored = Get-Median @($levelRows | Where-Object { $_.Candidate -eq $baseline } | ForEach-Object { [double]$_.Stored })
        foreach ($r in $levelRows | Sort-Object Round, Slot) {
            Write-Host ([string]::Format($inv, "  {0,-10} {1,-32} {2,14:N0} {3,14:N0} {4,5} {5,8:F1} {6,9:F0} {7,7:F2}GB {8,7:F2}GB {9,8:F1} {10,7}",
                    $r.Candidate, $r.Status, $r.Expanded, $r.Stored, $r.F, $r.Wall, $r.Value, ($r.PeakWs / 1GB), ($r.PeakPriv / 1GB),
                $r.BytesPerState, (Format-Ratio $(if ($baseStored -gt 0) { $r.Stored / $baseStored } else { 0 }))))
        }
        continue
    }

    $bytesHeader = if ($Mode -eq "suite") { "B/state" } else { "" }
    Write-Host ("  {0,-10} {1,10} {2,10} {3,8}   {4,8} {5,8} {6,8}" -f "candidate", "best", "median", $bytesHeader, "best x", "median x", $(if ($Mode -eq "suite") { "B/st x" } else { "" }))
    $base = $levelRows | Where-Object { $_.Candidate -eq $baseline }
    $baseBest = ($base | Measure-Object Value -Maximum).Maximum
    $baseMedian = Get-Median @($base | ForEach-Object { $_.Value })
    $baseBytes = Get-Median @($base | ForEach-Object { $_.BytesPerState })
    foreach ($c in $cands) {
        $mine = @($levelRows | Where-Object { $_.Candidate -eq $c.Name })
        if ($mine.Count -eq 0) { continue }
        $best = ($mine | Measure-Object Value -Maximum).Maximum
        $median = Get-Median @($mine | ForEach-Object { $_.Value })
        $bytes = Get-Median @($mine | ForEach-Object { $_.BytesPerState })
        $rb = if ($baseBest -gt 0) { $best / $baseBest } else { 0 }
        $rm = if ($baseMedian -gt 0) { $median / $baseMedian } else { 0 }
        $rbytes = if ($baseBytes -gt 0) { $bytes / $baseBytes } else { 0 }
        $g = $geo[$c.Name]
        if ($rb -gt 0 -and $rm -gt 0) { $g.Best += [Math]::Log($rb); $g.Median += [Math]::Log($rm); $g.N++ }
        if ($rbytes -gt 0) { $g.Bytes += [Math]::Log($rbytes); $g.NB++ }
        $valueFormat = if ($Mode -eq "physics") { "F2" } else { "F0" }
        Write-Host ("  {0,-10} {1,10} {2,10} {3,8}   {4,8} {5,8} {6,8}" -f $c.Name, $best.ToString($valueFormat, $inv), $median.ToString($valueFormat, $inv),
            $(if ($Mode -eq "suite") { $bytes.ToString("F1", $inv) } else { "" }), (Format-Ratio $rb), (Format-Ratio $rm),
            $(if ($Mode -eq "suite") { Format-Ratio $rbytes } else { "" }))
    }

    if ($Mode -eq "suite") {
        # Every build must do exactly the same search: same expansions, stored states and bound.
        $distinct = @($levelRows | ForEach-Object { "{0}/{1}/{2}" -f $_.Expanded, $_.Stored, $_.F } | Sort-Object -Unique)
        if ($distinct.Count -eq 1) {
            Write-Ok ([string]::Format($inv, "CHECK counts identical: expanded {0:N0}, stored {1:N0}, f {2}", $levelRows[0].Expanded, $levelRows[0].Stored, $levelRows[0].F))
        }
        else {
            $checkFailed = $true
            Write-ErrLine "CHECK FAILED: the candidates did not do the same search on $level (expanded/stored/f):"
            foreach ($c in $cands) {
                $mine = @($levelRows | Where-Object { $_.Candidate -eq $c.Name } | ForEach-Object { "{0}/{1}/{2}" -f $_.Expanded, $_.Stored, $_.F } | Sort-Object -Unique)
                Write-ErrLine ("  {0,-10} {1}" -f $c.Name, ($mine -join ", "))
            }
        }
    }
}

if ($Mode -ne "long" -and $Levels.Count -gt 1 -and $cands.Count -gt 1) {
    Write-Host ""
    Write-Host ("geometric mean over {0} levels, vs {1}" -f $Levels.Count, $baseline) -ForegroundColor White
    foreach ($c in $cands | Select-Object -Skip 1) {
        $g = $geo[$c.Name]
        if ($g.N -eq 0) { continue }
        $line = "  {0,-10} speed best {1}, median {2}" -f $c.Name, (Format-Ratio ([Math]::Exp($g.Best / $g.N))), (Format-Ratio ([Math]::Exp($g.Median / $g.N)))
        if ($Mode -eq "suite" -and $g.NB -gt 0) { $line += ", B/state " + (Format-Ratio ([Math]::Exp($g.Bytes / $g.NB))) }
        Write-Host $line
    }
}

if ($Mode -eq "long") {
    Write-Host ""
    Write-Info "long runs end on a time-dependent memory check, so counts may differ between candidates;"
    Write-Info "compare stored states and f reached in the same memory, and peak private bytes per stored state."
}

# --- CSV -------------------------------------------------------------------

$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine("# compare-solvers $Mode, $cpu, $([Environment]::ProcessorCount) cores, $plan, threads $Threads, $(Get-Date -Format s)")
[void]$sb.AppendLine("mode;round;slot;candidate;level;expanded;stored;f;seconds;value;unit;bytesPerState;status;wallSeconds;peakWorkingSetMB;peakPrivateMB")
foreach ($r in $rows) {
    [void]$sb.AppendLine(([string]::Format($inv, "{0};{1};{2};{3};{4};{5};{6};{7};{8:F3};{9:F2};{10};{11:F1};{12};{13:F2};{14:F0};{15:F0}",
                $r.Mode, $r.Round, $r.Slot, $r.Candidate, $r.Level, $r.Expanded, $r.Stored, $r.F, $r.Seconds, $r.Value, $unit,
                $r.BytesPerState, $r.Status, $r.Wall, ($r.PeakWs / 1MB), ($r.PeakPriv / 1MB))))
}
[System.IO.File]::WriteAllText($Out, $sb.ToString())
Write-Host ""
Write-Ok "Written: $Out"

if ($checkFailed) {
    Write-ErrLine "Node counts differ between candidates: the timings compare different searches."
    exit 1
}
