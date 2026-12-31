# SPDX-License-Identifier: Apache-2.0
# Smoke-test a verified Fire edge binary against a local, signed edge KB.
# Only a fresh user state root is written. Keep it for inspection.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Fire,
    [Parameter(Mandatory)][string] $Bundle,
    [Parameter(Mandatory)][string] $StateDir
)

$ErrorActionPreference = 'Stop'
$binary = (Get-Item -LiteralPath $Fire).FullName
$source = (Get-Item -LiteralPath $Bundle).FullName
if (-not (Test-Path -LiteralPath (Join-Path $source 'manifest.json') -PathType Leaf)) {
    throw 'Bundle must contain manifest.json and the matching signed release files.'
}
if (Test-Path -LiteralPath $StateDir) {
    throw 'Choose a new state directory. Existing state is never reused.'
}

function Invoke-FireCheck([string[]] $Arguments) {
    $result = & $binary @Arguments --scope user --state-dir $StateDir --json
    if ($LASTEXITCODE -ne 0) {
        throw "Fire $($Arguments[0]) failed with exit code $LASTEXITCODE."
    }
    return ($result -join "`n" | ConvertFrom-Json)
}

$version = Invoke-FireCheck @('version')
if ($version.channel -ne 'edge') { throw 'Expected an edge build of Fire.' }
$state = Invoke-FireCheck @('state', 'init')
if (-not $state.created -or -not $state.initialised) { throw 'Expected fresh state.' }
$sync = Invoke-FireCheck @('kb', 'sync', '--channel', 'edge', '--kb-source', $source)
if ($sync.trust -ne 'built_in' -or $sync.channel -ne 'edge' -or $sync.posture -ne 'fresh' -or
    -not $sync.synced -or $sync.release -le 0) {
    throw 'Expected a fresh edge release verified with the built-in keys.'
}
$check = Invoke-FireCheck @('kb', 'verify')
if (-not $check.verified -or $check.release -ne $sync.release -or $check.files -le 0) {
    throw 'The verified files do not match the synced release.'
}
$machine = Invoke-FireCheck @('kb', 'class')
$plan = Invoke-FireCheck @('plan', '--intent', 'balanced', '--brain', 'none')
if ($machine.release -ne $check.release -or $plan.kb_release -ne $check.release -or
    -not $machine.hardware_class -or $plan.hardware_class -ne $machine.hardware_class -or
    $plan.outcome -ne 'planned' -or $plan.stage -ne 'REVIEW' -or
    $plan.brain.kind -ne 'none' -or $plan.brain.leaves_machine -ne $false) {
    throw 'No local, reviewable plan for this machine and knowledge base. Inspect the state directory.'
}

[pscustomobject]@{
    fire = $version.version
    release = $check.release
    verified_files = $check.files
    hardware_class = $machine.hardware_class
    stage = $plan.stage
}
