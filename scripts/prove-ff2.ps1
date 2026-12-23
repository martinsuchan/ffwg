#Requires -Version 5.1
<#
.SYNOPSIS
    Long exact searches for Fish Fillets 2 (`ff2solve solve`, by layers or A*), for a
    PC left alone: with -Memory max they run until about 1 GB of RAM is free or
    Windows starts to page.

    Run it in a window of its own:  scripts\prove-ff2.ps1

    Leave the PC plugged in: on battery Windows all but stops programs once the
    screen is off, so the script keeps the screen on then.

    Waits until no other ff2solve is running, keeps the PC awake, and can be
    stopped with Ctrl+C and started again: lengths that are already ruled out are
    skipped. ff2solve itself writes new bounds and solutions to ff2\solutions.

.PARAMETER Tasks
    "room:length,length,...": search the room within these numbers of moves, in
    this order, until one search gets to its end. One that runs out of memory
    says nothing, so put the longest first.
    "room" alone: search it by A*, which raises the bound until memory runs out.
.PARAMETER Memory
    max, auto (for a PC in use) or a number of GB.
.PARAMETER Now
    Do not wait for another ff2solve. They would share the memory.
.EXAMPLE
    scripts\prove-ff2.ps1 -Tasks "68:173,168" -Memory auto
.EXAMPLE
    scripts\prove-ff2.ps1 -Tasks 43,66,51
#>
param(
    [string[]]$Tasks = @("29:176,154,143", "23:156,152"),
    [ValidatePattern('^(max|auto|\d+(\.\d+)?)$')]
    [string]$Memory = "max",
    [switch]$Now
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot "lib\common.ps1")
$target = Join-Path $repoRoot "ff2\rust\target"
$log = Join-Path $target "prove-ff2.log"

$exe = Join-Path $target "pgo\ff2solve.exe"
if (-not (Test-Path $exe)) { $exe = Join-Path $target "release\ff2solve.exe" }
if (-not (Test-Path $exe)) { Write-ErrLine "No ff2solve.exe. Run: scripts\build-ff2.ps1 -Pgo"; exit 1 }

# What the solution file knows: our moves and the proven bound.
function Get-Known {
    param([int]$Room)
    $file = Get-ChildItem (Join-Path $repoRoot "ff2\solutions") -Filter ("{0:000}_*.txt" -f $Room) | Select-Object -First 1
    if (-not $file) { throw "Room ${Room}: no solution file." }
    $known = @{ Moves = 0; Bound = 0 }
    foreach ($line in Get-Content $file.FullName -TotalCount 6) {
        if ($line -match '^moves: (\d+)') { $known.Moves = [int]$Matches[1] }
        if ($line -match '^at least: (\d+)') { $known.Bound = [int]$Matches[1] }
    }
    $known
}

# Read all tasks first, so that a typing mistake shows at once and not after hours.
$plan = foreach ($task in $Tasks) {
    if ($task -notmatch '^\s*(\d+)\s*(:\s*(?<lengths>\d+(\s*,\s*\d+)*)\s*)?$') {
        Write-ErrLine "Bad task '$task'. Write it like ""29:176,154"", or ""29"" for A*."; exit 1
    }
    $room = [int]$Matches[1]
    # 0 stands for A*, which needs no length.
    $lengths = if ($Matches['lengths']) { @($Matches['lengths'] -split '\s*,\s*' | ForEach-Object { [int]$_ }) } else { @(0) }
    Get-Known $room | Out-Null
    @{ Room = $room; Lengths = $lengths }
}

if (-not $Now) {
    # Between two searches of a queue there may be a short gap, hence the quiet time.
    $quiet = 0
    $told = $false
    while ($quiet -lt 15) {
        if (Get-Process ff2solve -ErrorAction SilentlyContinue) {
            $quiet = 0
            if (-not $told) { Write-Info "Waiting for another ff2solve to end (Ctrl+C stops waiting)..."; $told = $true }
        }
        elseif (-not $told) { break }
        Start-Sleep -Seconds 3
        $quiet += 3
    }
}

# Keeps Windows from going to sleep while this script runs. The screen may turn off, except on
# battery: there a PC with modern standby hardly lets a search run without it (docs/017).
Add-Type -Namespace Ff2 -Name Power -MemberDefinition `
    '[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);'
$stayAwake = [uint32]2147483649   # ES_CONTINUOUS | ES_SYSTEM_REQUIRED
$screenToo = [uint32]2147483651   # and ES_DISPLAY_REQUIRED
$asUsual = [uint32]2147483648     # ES_CONTINUOUS
try {
    foreach ($job in $plan) {
        $room = $job.Room
        foreach ($length in $job.Lengths) {
            $known = Get-Known $room
            if ($known.Bound -ge $known.Moves) { Write-Ok "Room ${room}: $($known.Moves) moves are proven shortest."; break }
            if ($length -and $length -lt $known.Bound) { Write-Info "Room ${room}: within $length moves is already ruled out."; break }

            $onBattery = @(Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | Where-Object BatteryStatus -eq 1).Count -gt 0
            if ($onBattery) { Write-WarnLine "On battery: the screen stays on, or Windows would slow the search down. Better plug the PC in." }
            [Ff2.Power]::SetThreadExecutionState($(if ($onBattery) { $screenToo } else { $stayAwake })) | Out-Null

            $what = if ($length) { "within $length" } else { "A*" }
            $how = if ($length) { @("--layers", "--max-moves", "$length", "--forget") } else { @() }
            Write-Step "Room ${room}: $what, memory $Memory, started $(Get-Date -Format HH:mm)"
            # Progress goes to stderr and so straight to the window; the result comes on stdout.
            $lines = @(& $exe solve $room @how --memory $Memory)
            $code = $LASTEXITCODE
            Write-Host ""
            $lines | ForEach-Object { Write-Info $_ }
            $stamp = Get-Date -Format "yyyy-MM-dd HH:mm"
            Add-Content -Path $log -Value ($lines | ForEach-Object { "$stamp  ${what}: $_" })
            if ($code -ne 0) { Write-ErrLine "ff2solve ended with code $code."; exit 1 }
            if (($lines -join "`n") -notmatch 'stopped \(') { break }
        }
    }

    Write-Step "Result"
    foreach ($room in $plan | ForEach-Object { $_.Room } | Select-Object -Unique) {
        $known = Get-Known $room
        $text = "Room ${room}: $($known.Moves) moves, at least $($known.Bound)"
        if ($known.Bound -ge $known.Moves) { Write-Ok "$text, proven shortest" } else { Write-Info $text }
    }
    if (Test-Path $log) { Write-Info "Log: $log" }
}
finally {
    [Ff2.Power]::SetThreadExecutionState($asUsual) | Out-Null
}
exit 0
