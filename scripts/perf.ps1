# Measures MDen's performance, compares it with perf/baseline.toml and checks the absolute limits
# of typing and scrolling (see docs/architecture.md#performance).
# Usage: scripts/perf.ps1 [-Update] [-Runs 20]
#   -Update  records the measures as the new baseline.
#   -Runs    number of launches per fixture for the startup and memory measures.
# The application runs on a separate desktop through scripts/headless.ps1.
param([switch]$Update, [int]$Runs = 20, [string]$Measure)
$ErrorActionPreference = 'Stop'
$invariant = [Globalization.CultureInfo]::InvariantCulture
$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path $root 'target\perf'
$fixtures = 5000, 50000
# A measure worse than its baseline by more than this ratio is a regression. Durations, measured
# by their median, vary more between runs than sizes.
function Tolerance([string]$Key) { if ($Key.EndsWith('_ms')) { 0.10 } else { 0.05 } }
# Absolute limits of the p95 latencies, beyond which a delay is perceptible: one frame at 120 Hz.
# These vary too much between runs to compare with the baseline.
function Limit([string]$Key) {
    if ($Key -match '^typing_.*_p95_ms$') { 8.0 } elseif ($Key -match '^scroll_.*_p95_ms$') { 8.33 } else { $null }
}

function Format-Number([double]$Value, [int]$Digits) { $Value.ToString("F$Digits", $invariant) }

function Percentile([double[]]$Values, [double]$Rank) {
    $sorted = $Values | Sort-Object
    $sorted[[Math]::Ceiling($sorted.Count * $Rank) - 1]
}

# Inner mode, on the separate desktop: launches the application on each fixture and prints the measures.
if ($Measure) {
    # Runs `mden <flag> <file>` and returns the measures it prints, by name.
    function Invoke-Mden([string]$Flag, [string]$File, [string[]]$Expected) {
        $output = Join-Path $work 'run.txt'
        $process = Start-Process -FilePath $Measure -ArgumentList $Flag, "`"$File`"" -NoNewWindow `
            -RedirectStandardOutput $output -PassThru
        # Reading the handle now keeps the exit code available after the process exits.
        $null = $process.Handle
        if (-not $process.WaitForExit(120000)) {
            $process.Kill()
            throw "mden $Flag $File did not exit within 120 s"
        }
        $values = @{}
        foreach ($line in Get-Content $output) {
            if ($line -match '^(\w+) = ([\d.]+)$') { $values[$Matches[1]] = [double]::Parse($Matches[2], $invariant) }
        }
        foreach ($key in $Expected) {
            if (-not $values.ContainsKey($key)) {
                throw "mden $Flag $File printed no $key (exit code $($process.ExitCode))"
            }
        }
        $values
    }
    foreach ($lines in $fixtures) {
        $file = Join-Path $work "$lines.md"
        $startup = @(); $memory = @()
        # The first launch warms the file cache and is not counted.
        for ($run = 0; $run -le $Runs; $run++) {
            $values = Invoke-Mden '--perf' $file 'startup_ms', 'peak_memory_mb'
            if ($run -gt 0) {
                $startup += $values['startup_ms']
                $memory += $values['peak_memory_mb']
            }
        }
        "startup_${lines}_ms = $(Format-Number (Percentile $startup 0.5) 1)"
        "memory_${lines}_mb = $(Format-Number (Percentile $memory 0.5) 1)"
        $typing = Invoke-Mden '--perf-typing' $file 'typing_median_ms', 'typing_p95_ms'
        "typing_${lines}_ms = $(Format-Number $typing['typing_median_ms'] 2)"
        "typing_${lines}_p95_ms = $(Format-Number $typing['typing_p95_ms'] 2)"
    }
    $scroll = Invoke-Mden '--perf-scroll' (Join-Path $work '50000.md') 'scroll_median_ms', 'scroll_p95_ms'
    "scroll_50000_ms = $(Format-Number $scroll['scroll_median_ms'] 2)"
    "scroll_50000_p95_ms = $(Format-Number $scroll['scroll_p95_ms'] 2)"
    exit 0
}

function Invoke-Checked {
    & $args[0] $args[1..($args.Count - 1)]
    if ($LASTEXITCODE) { throw "$($args -join ' ') failed with exit code $LASTEXITCODE" }
}

$results = [ordered]@{}
$binary = Join-Path $root 'target\release\mden.exe'
Push-Location $root
try {
    Write-Host 'Building the lightweight binary...'
    Invoke-Checked cargo build --release --quiet -p mden-app --no-default-features
    $results['binary_light_mb'] = Format-Number ((Get-Item $binary).Length / 1e6) 1
    Write-Host 'Building the default binary...'
    Invoke-Checked cargo build --release --quiet -p mden-app
    $results['binary_mb'] = Format-Number ((Get-Item $binary).Length / 1e6) 1

    Write-Host 'Measuring parsing...'
    # The first run, right after a build, is slower: it only warms the system.
    Invoke-Checked cargo bench --quiet -p mden-core --bench parse_edit | Out-Null
    $bench = Invoke-Checked cargo bench --quiet -p mden-core --bench parse_edit
    if (-not ("$bench" -match 'median ([\d.]+) ms')) { throw "Unexpected parse_edit output: $bench" }
    $results['parse_edit_ms'] = Format-Number ([double]::Parse($Matches[1], $invariant)) 3

    New-Item -ItemType Directory -Force $work | Out-Null
    Copy-Item (Join-Path $root 'assets\icons\mden\mden-600.png') (Join-Path $work 'mden.png')
    $section = [IO.File]::ReadAllText((Join-Path $root 'perf\fixture.md'))
    $sectionLines = ($section -split "`n").Count - 1
    foreach ($lines in $fixtures) {
        # Each section numbers its link and footnote labels, which a document defines once.
        $text = -join (1..[Math]::Ceiling($lines / $sectionLines) | ForEach-Object { $section.Replace('{n}', "$_") })
        [IO.File]::WriteAllText((Join-Path $work "$lines.md"), "# Performance fixture`n`n$text")
    }

    Write-Host "Measuring startup and memory ($Runs launches per fixture), typing and scrolling..."
    $measures = Invoke-Checked powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'headless.ps1') `
        powershell -NoProfile -ExecutionPolicy Bypass -File $PSCommandPath -Measure $binary -Runs $Runs
    foreach ($line in $measures) {
        if ($line -match '^(\w+) = ([\d.]+)$') { $results[$Matches[1]] = $Matches[2] }
    }
    foreach ($key in 'startup_5000_ms', 'startup_50000_ms', 'typing_5000_p95_ms', 'typing_50000_p95_ms', 'scroll_50000_p95_ms') {
        if (-not $results.Contains($key)) { throw "Measure $key missing: $measures" }
    }
} finally {
    Pop-Location
}

$baselinePath = Join-Path $root 'perf\baseline.toml'
$baseline = @{}
if (Test-Path $baselinePath) {
    foreach ($line in Get-Content $baselinePath) {
        if ($line -match '^(\w+) = ([\d.]+)$') { $baseline[$Matches[1]] = [double]::Parse($Matches[2], $invariant) }
    }
}

# Every measure is better when lower.
$regressions = 0
$overLimit = 0
$rows = foreach ($key in $results.Keys) {
    $value = [double]::Parse($results[$key], $invariant)
    $row = [ordered]@{ Measure = $key; Value = $results[$key]; Baseline = ''; Change = ''; Status = 'new' }
    $limit = Limit $key
    if ($null -ne $limit) {
        $row.Baseline = "limit $(Format-Number $limit 2)"
        $row.Status = if ($value -gt $limit) { $overLimit++; 'OVER LIMIT' } else { 'ok' }
    } elseif ($baseline.ContainsKey($key) -and $baseline[$key] -gt 0) {
        $change = $value / $baseline[$key] - 1
        $row.Baseline = Format-Number $baseline[$key] 3
        $row.Change = (Format-Number ($change * 100) 1) + ' %'
        $row.Status = if ($change -gt (Tolerance $key)) { $regressions++; 'REGRESSION' } elseif ($change -lt -(Tolerance $key)) { 'better' } else { 'ok' }
    }
    [pscustomobject]$row
}
$rows | Format-Table -AutoSize | Out-Host

if ($Update) {
    $content = @('# MDen performance baseline, recorded by scripts/perf.ps1 -Update on the development machine.')
    $content += foreach ($key in $results.Keys) { "$key = $($results[$key])" }
    [IO.File]::WriteAllText($baselinePath, ($content -join "`n") + "`n")
    Write-Host "Baseline recorded in perf\baseline.toml."
} elseif ($regressions -or $overLimit) {
    if ($regressions) { Write-Host "$regressions measure(s) regressed beyond their tolerance (10 % for durations, 5 % for sizes)." }
    if ($overLimit) { Write-Host "$overLimit latency(ies) over their absolute limit (8 ms for typing, 8.33 ms for scrolling)." }
    exit 1
} elseif (-not $baseline.Count) {
    Write-Host 'No baseline yet: run scripts/perf.ps1 -Update to record one.'
}
