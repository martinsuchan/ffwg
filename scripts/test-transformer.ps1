# Runs the transformer/ suite: gadget truth tables, dense == fast executors,
# distance fields vs a BFS oracle, the physics on micro levels, the in-network
# solver on tiny levels, and (when the solver's Release build exists) one
# level move by move against `ffsolve trace`.
#
#   scripts\test-transformer.ps1            unit suite
#   scripts\test-transformer.ps1 -Full      + every level's distance fields and
#                                             every reference solution vs C#
param([switch]$Full)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$env:OPENBLAS_NUM_THREADS = '1'
Push-Location (Join-Path $root 'transformer')
try {
    python -m unittest discover tests -v
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($Full) {
        python -m fft distance --all
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        python -m fft verify --all
        exit $LASTEXITCODE
    }
}
finally {
    Pop-Location
}
