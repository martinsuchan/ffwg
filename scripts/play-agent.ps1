#Requires -Version 5.1
<#
.SYNOPSIS
    Let an AI agent play Fish Fillets levels through the `ffgame` text harness, and
    record how it did (solver/docs/038).

    Run from the repository root:
        scripts\play-agent.ps1 -Level start                     # Claude Code plays 'start' (macro track)
        scripts\play-agent.ps1 -Level start,wc -Track raw       # several levels, raw track
        scripts\play-agent.ps1 -Level start -Agent none         # only prepare the session; play it yourself or with any agent

    Each run gets its own folder under solver\runs\ (git-ignored) with the session, the
    agent's transcript and report.json; one summary line per run is appended to
    solver\runs\results.csv.

    The agent works through `claude -p` (Claude Code's non-interactive mode), so it runs
    on a Claude Pro/Max subscription without an API key. It may run only `ffgame`; file
    reading, editing and web tools are denied, so it cannot look up solutions.

.PARAMETER Level
    One or more level or scenario names (see: ffgame levels), e.g. lift-light-lid.
.PARAMETER Track
    raw (moves only), macro (+ goto/push/exit/reach) or full (+ search/solve). Default macro.
.PARAMETER Agent
    claude (default) or none.
.PARAMETER ClaudeExe
    Path to the claude CLI. Default: 'claude' on PATH, else the binary bundled with the
    newest Claude Code VS Code extension (~\.vscode\extensions\anthropic.claude-code-*).
.PARAMETER Model
    Passed to claude --model (e.g. opus, sonnet). Default: the CLI's default.
.PARAMETER MaxTurns
    Passed to claude --max-turns. Default 200.
.PARAMETER SolverMaxSeconds
    Full track: the longest one `search` or `solve` call may run. Default 60; 0 = no limit.
.PARAMETER SolverBudget
    Full track: the seconds all `search`/`solve` calls of a run may take together.
    Default 600; 0 = no limit. Without limits an agent can spend most of an hour waiting
    for A* on a level it cannot solve (solver/docs/040).
.PARAMETER Anonymous
    Hide the level name from the agent.
.PARAMETER NoBuild
    Skip building the harness.
#>
param(
    [Parameter(Mandatory = $true)][string[]]$Level,
    [ValidateSet("raw", "macro", "full")][string]$Track = "macro",
    [ValidateSet("claude", "none")][string]$Agent = "claude",
    [string]$ClaudeExe,
    [string]$Model,
    [int]$MaxTurns = 200,
    [double]$SolverMaxSeconds = 60,
    [double]$SolverBudget = 600,
    [switch]$Anonymous,
    [switch]$NoBuild
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$solverDir = Join-Path $repoRoot "solver"
$harnessProject = Join-Path $solverDir "src\FishFillets.Harness\FishFillets.Harness.csproj"
$exeDir = Join-Path $solverDir "src\FishFillets.Harness\bin\Release\net11.0"
$exe = Join-Path $exeDir "ffgame.exe"
$promptTemplate = Join-Path $solverDir "src\FishFillets.Harness\agent-prompt.md"
$runsDir = Join-Path $solverDir "runs"
. (Join-Path $PSScriptRoot "lib\common.ps1")

if (-not $NoBuild) {
    Write-Step "Building the harness (ffgame)"
    dotnet build $harnessProject -c Release --nologo -v quiet
    if ($LASTEXITCODE -ne 0) { Write-ErrLine "Build failed."; exit 1 }
}
if (-not (Test-Path $exe)) { Write-ErrLine "ffgame.exe not found at $exe - build it first."; exit 1 }

if ($Agent -eq "claude") {
    if (-not $ClaudeExe) {
        $onPath = Get-Command claude -ErrorAction SilentlyContinue
        if ($onPath) {
            $ClaudeExe = $onPath.Source
        }
        else {
            # The VS Code extension ships the same CLI as a native binary; take the newest.
            $bundled = Get-ChildItem (Join-Path $env:USERPROFILE ".vscode\extensions") -Directory -Filter "anthropic.claude-code-*" -ErrorAction SilentlyContinue |
                ForEach-Object { Join-Path $_.FullName "resources\native-binary\claude.exe" } |
                Where-Object { Test-Path $_ } |
                Sort-Object { (Get-Item $_).LastWriteTime } -Descending |
                Select-Object -First 1
            if ($bundled) { $ClaudeExe = $bundled }
        }
    }
    if (-not $ClaudeExe -or -not (Test-Path $ClaudeExe)) {
        Write-ErrLine "The 'claude' CLI was not found (not on PATH, not in the VS Code extension). Install Claude Code's CLI, pass -ClaudeExe, or use -Agent none."
        exit 1
    }
    Write-Info "Agent CLI: $ClaudeExe ($(& $ClaudeExe --version))"
}

New-Item -ItemType Directory -Force $runsDir | Out-Null
$resultsCsv = Join-Path $runsDir "results.csv"
$csvHeader = "time;level;track;agent;model;solved;moves;best;efficiency;commands;undos;deaths;errors;seconds;agentSeconds;solverSeconds;simulations"
if (-not (Test-Path $resultsCsv)) {
    $csvHeader | Set-Content -Encoding UTF8 $resultsCsv
}
else {
    # Older files lack the last columns: widen the header, keep the rows.
    $csvLines = @(Get-Content -Encoding UTF8 $resultsCsv)
    if ($csvLines.Count -gt 0 -and $csvLines[0] -ne $csvHeader) {
        $csvLines[0] = $csvHeader
        $csvLines | Set-Content -Encoding UTF8 $resultsCsv
    }
}

foreach ($lv in $Level) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $runDir = Join-Path $runsDir "$stamp-$lv-$Track"
    New-Item -ItemType Directory -Force $runDir | Out-Null
    $session = Join-Path $runDir ".ffgame"

    Write-Step "Level $lv ($Track) -> $runDir"
    $newArgs = @("new", $lv, "--track", $Track, "--session", $session)
    if ($Anonymous) { $newArgs += "--anonymous" }
    $newArgs += @("--solver-max", "$SolverMaxSeconds", "--solver-budget", "$SolverBudget")
    & $exe @newArgs | Out-Null
    if ($LASTEXITCODE -ne 0) { Write-ErrLine "Could not start a session for '$lv'."; continue }

    $prompt = (Get-Content -Raw $promptTemplate).Replace("{TRACK}", $Track)
    Set-Content -Encoding UTF8 (Join-Path $runDir "prompt.md") $prompt

    if ($Agent -eq "none") {
        Write-Info "Session ready. To play it, put ffgame on PATH and point it at the session:"
        Write-Info "  `$env:PATH = `"$exeDir;`$env:PATH`"; `$env:FFGAME_SESSION = `"$session`""
        Write-Info "Then give any agent the prompt in $(Join-Path $runDir 'prompt.md')."
        continue
    }

    # The agent sees ffgame on PATH and the session through FFGAME_SESSION; it may run
    # nothing else. Working directory = the run folder, away from the repository.
    $oldPath = $env:PATH; $oldSession = $env:FFGAME_SESSION
    $env:PATH = "$exeDir;$env:PATH"
    $env:FFGAME_SESSION = $session
    $claudeArgs = @("-p", $prompt,
        "--allowedTools", "Bash(ffgame:*)",
        # Also no background tasks or wake-ups: the agent waits for each ffgame answer.
        "--disallowedTools", "Read,Edit,Write,Glob,Grep,WebFetch,WebSearch,NotebookEdit,Agent,Monitor,ScheduleWakeup,CronCreate,RemoteTrigger",
        "--max-turns", "$MaxTurns")
    if ($Model) { $claudeArgs += @("--model", $Model) }
    $transcript = Join-Path $runDir "transcript.txt"
    # claude writes UTF-8; without this PowerShell decodes it with the console's OEM code
    # page and the transcript gets mojibake (a UTF-8 multiplication sign turns into two box-drawing characters).
    $oldConsoleEncoding = [Console]::OutputEncoding
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    Push-Location $runDir
    try {
        & $ClaudeExe @claudeArgs 2>&1 | Tee-Object -FilePath $transcript
    }
    finally {
        Pop-Location
        [Console]::OutputEncoding = $oldConsoleEncoding
        $env:PATH = $oldPath; $env:FFGAME_SESSION = $oldSession
    }

    $reportJson = & $exe report --json --session $session
    Set-Content -Encoding UTF8 (Join-Path $runDir "report.json") $reportJson
    $r = $reportJson | ConvertFrom-Json
    $line = @((Get-Date -Format s), $lv, $Track, $Agent, $Model, $r.solved, $r.solutionMoves, $r.bestKnown,
        $r.efficiency, $r.commands, $r.undos, $r.deaths, $r.errors, [math]::Round($r.elapsedSeconds),
        [math]::Round($r.agentSeconds), [math]::Round($r.solverSeconds), $r.simulations) -join ";"
    Add-Content -Encoding UTF8 $resultsCsv $line
    Write-Info ("Time: {0:0} s = agent {1:0} s + commands {2:0} s (solver {3:0} s)" -f $r.elapsedSeconds, $r.agentSeconds, $r.toolSeconds, $r.solverSeconds)
    if ($r.solved) { Write-Ok "Solved in $($r.solutionMoves) moves (best known $($r.bestKnown))." }
    else { Write-WarnLine "Not solved. Transcript: $transcript" }
}
