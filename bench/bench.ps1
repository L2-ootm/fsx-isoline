<#
.SYNOPSIS
  Reproducible fsx benchmark on one tree (default: C:\Windows, a large tree every Windows machine has).

.DESCRIPTION
  Method (see docs/BENCHMARKS.md):
    1. One warm-up pass of each tool so both read from a warm OS metadata cache.
    2. Baseline: PowerShell Get-ChildItem -Recurse -File -Force | Measure-Object Length -Sum, timed $Runs times.
    3. fsx scan --mode exact, timed $Runs times (full walk + index write).
    4. Index queries (du, find, since), each timed $QueryRuns times; median reported.
  The index goes to a throwaway FSX_HOME, so nothing on the machine changes except that folder.
  Output: one JSON object with medians in milliseconds, file counts and machine facts (CPU, cores, OS build).

.EXAMPLE
  cargo build --release
  pwsh bench/bench.ps1 -Fsx target/release/fsx.exe -Root C:\Windows
#>
param(
    [string]$Fsx = "target/release/fsx.exe",
    [string]$Root = "C:\Windows",
    [int]$Runs = 3,
    [int]$QueryRuns = 15
)
$ErrorActionPreference = "Stop"
$Fsx = (Resolve-Path $Fsx).Path
$env:FSX_HOME = Join-Path ([IO.Path]::GetTempPath()) ("fsx-bench-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force $env:FSX_HOME | Out-Null

function Median([double[]]$xs) { $s = $xs | Sort-Object; $s[[int][math]::Floor(($s.Count - 1) / 2)] }
function TimeMs([scriptblock]$b) { (Measure-Command $b).TotalMilliseconds }

# Warm-up
$null = & $Fsx scan $Root --mode exact --json
$gciFiles = (Get-ChildItem -LiteralPath $Root -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum)

$gci = @(); $scan = @()
for ($i = 0; $i -lt $Runs; $i++) {
    $gci += TimeMs { $null = Get-ChildItem -LiteralPath $Root -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum }
    $scan += TimeMs { $script:last = & $Fsx scan $Root --mode exact --json }
}
$scanJson = $script:last | ConvertFrom-Json
$duJson = & $Fsx du $Root --json | ConvertFrom-Json

$q = [ordered]@{
    du    = @($Root, "--top", "15")
    find  = @($Root, "--ext", "dll", "--min-size", "10MB")
    since = @("7d", $Root)
}
$queries = [ordered]@{}
foreach ($k in $q.Keys) {
    $t = @()
    for ($i = 0; $i -lt $QueryRuns; $i++) { $a = $q[$k]; $t += TimeMs { $null = & $Fsx $k @a --json } }
    $queries[$k] = [math]::Round((Median $t), 1)
}

$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1)
$os = Get-CimInstance Win32_OperatingSystem
[ordered]@{
    date              = (Get-Date -Format "yyyy-MM-dd")
    root              = $Root
    files_fsx         = $scanJson.files
    dirs_fsx          = $scanJson.dirs
    files_gci         = $gciFiles.Count
    bytes_fsx         = $duJson.bytes
    cut_dirs          = $scanJson.cut_dirs
    walk_s            = $scanJson.walk_s
    bytes_gci         = $gciFiles.Sum
    get_childitem_ms  = [math]::Round((Median $gci), 0)
    fsx_scan_exact_ms = [math]::Round((Median $scan), 0)
    query_median_ms   = $queries
    runs              = $Runs
    query_runs        = $QueryRuns
    cpu               = $cpu.Name.Trim()
    logical_cpus      = $cpu.NumberOfLogicalProcessors
    os                = "$($os.Caption) $($os.BuildNumber)"
    fsx_version       = (& $Fsx --version)
} | ConvertTo-Json -Depth 4

Remove-Item -Recurse -Force $env:FSX_HOME
