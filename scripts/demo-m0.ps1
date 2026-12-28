# SPDX-License-Identifier: Apache-2.0
# Ever Fire: the M0 "Foundations" demo for one machine (spec F20, D-F20-6).
#
# Shows: the binary, a state root created in a throw-away folder, its layout, and a second
# lock holder being refused with exit code 4. It changes nothing else on the machine and
# exits non-zero if a step does not behave as M0 says.
#
#   scripts\demo-m0.ps1                              builds fire (release) from this source tree
#   $env:FIRE_BIN = 'C:\path\fire.exe'; scripts\demo-m0.ps1    uses that binary
#
# For Windows PowerShell 5.1 and newer. On Linux and macOS use demo-m0.sh.

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot

function Step([string] $title) {
    Write-Host ''
    Write-Host "== $title =="
}

function Fail([string] $message) {
    Write-Host "FAILED: $message"
    exit 1
}

if ($env:FIRE_BIN) {
    $fire = $env:FIRE_BIN
}
else {
    Step 'build fire (release)'
    Push-Location $here
    try {
        & cargo build --release --locked -p fire-cli
        if ($LASTEXITCODE -ne 0) { Fail 'the build failed' }
    }
    finally {
        Pop-Location
    }
    $fire = Join-Path $here 'target\release\fire.exe'
    if (-not (Test-Path $fire)) { $fire = Join-Path $here 'target\release\fire' }
}
if (-not (Test-Path $fire)) { Fail "no fire binary at $fire" }

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('fire-demo-' + [System.Guid]::NewGuid().ToString('N'))
$root = Join-Path $work 'state'
New-Item -ItemType Directory -Path $work | Out-Null
$holder = $null

# Print the command, then run it.
function Fire {
    Write-Host ('$ fire ' + ($args -join ' '))
    & $fire @args
}

function LockState {
    $report = & $fire state --json --state-dir $root | ConvertFrom-Json
    return $report.lock.state
}

try {
    Step '1. the binary'
    Fire --version
    if ($LASTEXITCODE -ne 0) { Fail 'fire --version failed' }

    Step '2. create the state root in a throw-away folder'
    Fire state init --state-dir $root
    if ($LASTEXITCODE -ne 0) { Fail 'fire state init failed' }

    Step '3. the layout'
    Write-Host "$ Get-ChildItem $root"
    Get-ChildItem -Force $root | Format-Table Mode, Length, Name -AutoSize | Out-String | Write-Host
    Fire state --json --state-dir $root
    foreach ($entry in 'fire.json', 'config.json', 'admin.token', 'ownership.jsonl', 'lock', 'runs', 'tmp') {
        if (-not (Test-Path (Join-Path $root $entry))) { Fail "$entry is missing from the state root" }
    }

    Step '4. the single-writer lock: a second holder is refused'
    Write-Host "$ fire state hold --seconds 30 --state-dir $root      # in the background"
    $holder = Start-Process -FilePath $fire -PassThru -NoNewWindow `
        -ArgumentList @('state', 'hold', '--seconds', '30', '--state-dir', ('"' + $root + '"'))
    $tries = 0
    while ((LockState) -ne 'held') {
        $tries += 1
        if ($tries -ge 200) { Fail 'the first holder never took the lock' }
        Start-Sleep -Milliseconds 100
    }
    Fire state --state-dir $root

    Write-Host "$ fire state hold --seconds 1 --state-dir $root      # the second holder"
    # This one is expected to fail; its message on standard error must not stop the script.
    $ErrorActionPreference = 'Continue'
    & $fire state hold --seconds 1 --state-dir $root
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    Write-Host "exit code: $code"
    if ($code -ne 4) { Fail "expected exit code 4 (state_locked), got $code" }

    Step '5. the first holder ends; the lock is free again'
    # Only the process this script started.
    Stop-Process -Id $holder.Id -Force
    $holder.WaitForExit()
    $holder = $null
    Fire state --state-dir $root
    Fire state hold --seconds 1 --state-dir $root
    if ($LASTEXITCODE -ne 0) { Fail 'a new holder could not take the lock' }
    Fire state --state-dir $root
    if ((LockState) -ne 'free') { Fail 'the lock is not free at the end' }

    Write-Host ''
    Write-Host 'M0 demo: OK'
}
finally {
    if ($holder -and -not $holder.HasExited) { Stop-Process -Id $holder.Id -Force }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
