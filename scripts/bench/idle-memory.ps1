# SPDX-License-Identifier: GPL-3.0-or-later
#
# K-8.4: idle memory of the real Kipple app on Windows (macOS, Linux: idle-memory.sh).
# Starts the release binary in portable mode (a `portable` marker next to it, so its data goes
# to a fresh `KippleData` folder there), lets it idle with its window open on the first screen,
# and sums the app and its WebView2 processes (msedgewebview2.exe children): working set and
# private bytes, as spike S8 did.
#
#   pwsh scripts/bench/idle-memory.ps1 target\release\kipple.exe [out-dir]   # $env:RUNS=3 WAIT=45 IDLE=30
#
# Writes <out-dir>\idle.txt (key=value, the median run by working set) and <out-dir>\idle.md.
param(
  [Parameter(Mandatory = $true)][string]$Bin,
  [string]$Out = "bench-out"
)
$ErrorActionPreference = "Stop"

$runs = if ($env:RUNS) { [int]$env:RUNS } else { 3 }
$wait = if ($env:WAIT) { [int]$env:WAIT } else { 45 }
$idle = if ($env:IDLE) { [int]$env:IDLE } else { 30 }
$dir = Split-Path -Parent (Resolve-Path $Bin)
New-Item -ItemType Directory -Force $Out | Out-Null
New-Item -ItemType File -Force (Join-Path $dir "portable") | Out-Null

function Get-Tree([int]$root) {
  $all = Get-CimInstance Win32_Process
  $ids = @($root)
  $frontier = @($root)
  while ($frontier.Count -gt 0) {
    $children = @($all | Where-Object { $frontier -contains $_.ParentProcessId } | ForEach-Object { [int]$_.ProcessId })
    $ids += $children
    $frontier = $children
  }
  $all | Where-Object { $ids -contains $_.ProcessId }
}

$rows = @()
try {
  foreach ($run in 1..$runs) {
    Remove-Item -Recurse -Force (Join-Path $dir "KippleData") -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $Bin -PassThru -RedirectStandardError (Join-Path $Out "idle-$run.log")
    Start-Sleep -Seconds ($wait + $idle)
    if ($p.HasExited) { throw "run ${run}: the app exited early" }
    $tree = @(Get-Tree $p.Id)
    $ws = ($tree | Measure-Object -Property WorkingSetSize -Sum).Sum
    $priv = ($tree | Measure-Object -Property PrivatePageCount -Sum).Sum
    $rows += [pscustomobject]@{ Run = $run; Processes = $tree.Count; WorkingSet = $ws; Private = $priv }
    "$run`t$($tree.Count)`t$ws`t$priv"
    $tree | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
  }
} finally {
  Remove-Item -Force (Join-Path $dir "portable") -ErrorAction SilentlyContinue
  Remove-Item -Recurse -Force (Join-Path $dir "KippleData") -ErrorAction SilentlyContinue
}

$sorted = @($rows | Sort-Object WorkingSet)
$m = $sorted[[int][math]::Floor(($sorted.Count - 1) / 2)]
$wsMb = [math]::Floor($m.WorkingSet / 1MB)
$privMb = [math]::Floor($m.Private / 1MB)
@("idle_processes=$($m.Processes)", "idle_rss_mb=$wsMb", "idle_private_mb=$privMb") | Set-Content (Join-Path $Out "idle.txt")
@(
  "### Idle memory · Windows · window open, first launch (median of $runs, ${wait}s start + ${idle}s idle)",
  "",
  "| Processes | Working set (MiB) | Private bytes (MiB) |",
  "|---|---|---|",
  "| $($m.Processes) | $wsMb | $privMb |"
) | Set-Content (Join-Path $Out "idle.md")
Get-Content (Join-Path $Out "idle.txt"), (Join-Path $Out "idle.md")
