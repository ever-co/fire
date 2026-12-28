# SPDX-License-Identifier: Apache-2.0
# Ever Fire: the M8 demo (spec F20, D-F20-22; the managed half is F19's fake controller).
#
# Shows: F19's fake controller driving the built fire end to end - attach, the policy, a run,
# a delegated restart through the stand-in, metrics and telemetry pulled, a key and the extra
# address, an update, detach - then the mechanical items of the release checklist for an edge
# release (cargo xtask release-check --channel edge, docs/releasing.md). Every state root is a
# throw-away one made by the tests; nothing else on the machine changes. It runs every step,
# then exits non-zero if any step did not behave as M8 says - including a step whose piece is
# not built in this tree yet, which it names.
#
# The items about the repository as a whole (RC-P) are not run here: their sign-offs are the
# maintainers'.
#
#   scripts\demo-m8.ps1                                        builds fire (release) from this source tree
#   $env:FIRE_BIN = 'C:\path\fire.exe'; scripts\demo-m8.ps1    uses that binary
#
# RC-9's naming check needs a checker and a word list of your own:
# set FIRE_NAMING_CHECKER and FIRE_NAMING_DENYLIST to pass them on; without them RC-9 is
# reported as not run.
#
# For Windows PowerShell 5.1 and newer. On Linux and macOS use demo-m8.sh.

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot
$failed = New-Object System.Collections.Generic.List[string]

function Step([string] $title) {
    Write-Host ''
    Write-Host "== $title =="
}

function Miss([string] $message) {
    Write-Host "NOT MET: $message"
    $failed.Add($message)
}

if ($env:FIRE_BIN) {
    $fire = $env:FIRE_BIN
}
else {
    Step 'build fire (release)'
    Push-Location $here
    try {
        & cargo build --release --locked -p fire-cli -p fire-launch
        if ($LASTEXITCODE -ne 0) { Write-Host 'FAILED: the build failed'; exit 1 }
    }
    finally {
        Pop-Location
    }
    $fire = Join-Path $here 'target\release\fire.exe'
    if (-not (Test-Path $fire)) { $fire = Join-Path $here 'target\release\fire' }
}
if (-not (Test-Path $fire)) { Write-Host "FAILED: no fire binary at $fire"; exit 1 }
# The controller uses this binary except where the machine's stand-in needs a debug build.
$env:FIRE_BIN = (Resolve-Path $fire).Path

Step '1. the binary'
Write-Host '$ fire --version'
& $fire --version
if ($LASTEXITCODE -ne 0) { Miss 'fire --version failed' }

Step '2. the managed half: the fake controller drives fire end to end (F19)'
if (-not (Test-Path (Join-Path $here 'tests\controller\Cargo.toml'))) {
    Miss "the fake controller (package fire-fake-controller, tests/controller) is not in this tree yet"
}
else {
    Write-Host '$ cargo test --locked -p fire-fake-controller'
    Push-Location $here
    try {
        # cargo writes its progress on standard error; that must not stop the script.
        $ErrorActionPreference = 'Continue'
        Write-Host 'Building the debug CLI and launcher for system stand-in scenarios'
        & cargo build --locked -p fire-cli -p fire-launch
        if ($LASTEXITCODE -ne 0) { throw 'The stand-in build failed' }
        & cargo test --locked -p fire-fake-controller
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
    }
    finally {
        Pop-Location
    }
    if ($code -ne 0) { Miss 'a scenario of the fake controller failed (see above)' }
    # What is still owed: each ignored scenario names the piece or the machine that owes it.
    Write-Host '$ cargo test --locked -p fire-fake-controller -- --ignored --list'
    Push-Location $here
    try {
        $ErrorActionPreference = 'Continue'
        $listed = & cargo test --locked -q -p fire-fake-controller -- --ignored --list 2>$null
        $ErrorActionPreference = 'Stop'
    }
    finally {
        Pop-Location
    }
    $listed | Where-Object { $_ -match ': test$' } | ForEach-Object { Write-Host "owed: $_" }
}

Step "2b. FC-3 and FC-4 over the path's development release and the operating system's stand-in (F19)"
Write-Host '$ cargo test --locked -p fire-cli --test path -- an_attached_machine_whose_policy_says_auto a_restart_the_controller_makes'
Push-Location $here
try {
    $ErrorActionPreference = 'Continue'
    & cargo test --locked -p fire-cli --test path -- an_attached_machine_whose_policy_says_auto a_restart_the_controller_makes
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
}
finally {
    Pop-Location
}
if ($code -ne 0) { Miss 'approval by policy (FC-3) or a delegated restart (FC-4) failed (see above)' }

Step '3. the release checklist, every-release tier, for an edge release (docs/releasing.md)'
$xtaskMain = Join-Path $here 'crates\xtask\src\main.rs'
if (-not (Select-String -Path $xtaskMain -SimpleMatch -Quiet -Pattern '"release-check"')) {
    Miss "cargo xtask release-check is not in this tree yet"
}
else {
    # RC-6 compares the command page with the binary under test.
    $checkArgs = @('xtask', 'release-check', '--channel', 'edge', '--fire', $env:FIRE_BIN)
    if ($env:FIRE_NAMING_CHECKER -and $env:FIRE_NAMING_DENYLIST) {
        $checkArgs += @('--naming-checker', $env:FIRE_NAMING_CHECKER, '--naming-denylist', $env:FIRE_NAMING_DENYLIST)
    }
    else {
        Write-Host 'RC-9 runs without the naming checker: FIRE_NAMING_CHECKER and FIRE_NAMING_DENYLIST are not set'
    }
    Write-Host ('$ cargo ' + ($checkArgs -join ' '))
    Push-Location $here
    try {
        $ErrorActionPreference = 'Continue'
        & cargo @checkArgs
        $code = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
    }
    finally {
        Pop-Location
    }
    if ($code -ne 0) { Miss 'a mechanical item of the checklist failed (see above)' }
}

Write-Host ''
if ($failed.Count -gt 0) {
    Write-Host 'M8 demo: NOT MET'
    foreach ($item in $failed) { Write-Host "  - $item" }
    exit 1
}
Write-Host 'M8 demo: OK'
