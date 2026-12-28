# SPDX-License-Identifier: Apache-2.0
# Run with PowerShell on Windows. Parse the template, never invoke the installer. Only
# evaluate the read-only path checks. Every file and ACL below is a stand-in.
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot '..\..\packaging\install.ps1'
$tokens = $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
if ($ast.Extent.Text -match '\$env:ProgramData|[^\x00-\x7f]') { throw 'caller-controlled data path or non-ASCII template' }
$names = @('Resolve-MachineData', 'Assert-LedgerItem', 'Get-CheckedLedgerFolder')
$checks = $ast.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names
}, $false)
if ($checks.Count -ne $names.Count) { throw 'missing path checks' }
foreach ($check in $checks) { . ([scriptblock]::Create($check.Extent.Text)) }

function Assert-Refused([scriptblock] $Check) {
    try { & $Check | Out-Null } catch { return }
    throw "check accepted an unsafe value: $Check"
}

if ((Resolve-MachineData '%systemdrive%\ProgramData' 'F:\Windows') -ne 'F:\ProgramData') { throw 'system drive' }
if ((Resolve-MachineData 'E:\Shared\Data\' 'F:\Windows') -ne 'E:\Shared\Data') { throw 'relocated data' }
foreach ($bad in @('', '%Other%\Data', 'C:relative', '\Data', '\\host\share', 'C:\x\..\Data', 'Z:\%Other%')) {
    Assert-Refused { Resolve-MachineData $bad 'F:\Windows' }
}
Assert-Refused { Resolve-MachineData '%SystemDrive%\ProgramData' '' }

# These local functions stand in for all machine and filesystem queries made by the checks.
function Get-MachineData { return 'C:\Sample' }
function Test-Path([string] $LiteralPath) { return $true }
function Get-Item([string] $LiteralPath, [switch] $Force) {
    $attributes = if ($LiteralPath -eq $link) { [IO.FileAttributes]::ReparsePoint } else { 0 }
    return [pscustomobject]@{ FullName = $LiteralPath; PSIsContainer = $true; Attributes = $attributes }
}
function Get-ChildItem([string] $LiteralPath, [switch] $Force) {
    return [pscustomobject]@{ Name = $file; FullName = "$LiteralPath\$file"; PSIsContainer = $false; Attributes = 0 }
}
function Get-Acl([string] $LiteralPath) {
    $acl = [pscustomobject]@{ Sid = $owner }
    $acl | Add-Member -MemberType ScriptMethod -Name GetOwner -Value { [pscustomobject]@{ Value = $this.Sid } }
    return $acl
}

$owner = 'S-1-5-18'
$link = ''
$file = 'ledger.jsonl'
if ((Get-CheckedLedgerFolder) -ne 'C:\Sample\Ever\Fire\helper') { throw 'ordinary machine folder' }
$link = 'C:\Sample\Ever'
Assert-Refused { Get-CheckedLedgerFolder }
$link = ''
$owner = 'S-1-5-21-1-2-3-1001'
Assert-Refused { Get-CheckedLedgerFolder }
$owner = 'S-1-5-32-544'
$file = 'unrelated.txt'
Assert-Refused { Get-CheckedLedgerFolder }
Write-Output 'Windows machine ledger checks passed.'
