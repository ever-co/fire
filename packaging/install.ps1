# SPDX-License-Identifier: Apache-2.0
<#
.SYNOPSIS
Installs Ever Fire, from this package or from the release host, or uninstalls it (spec F17,
D-F17-13, D-F17-17, D-F17-18, D-F17-30, D-F17-47).

.DESCRIPTION
Beside a package's release.json it installs fire.exe, fire-helper.exe and fire-launch.exe, which
sit beside this script, after checking each against it. Alone (the one-line installer, stamped
for its channel) it downloads the channel's newest release: release.json must be the document
the channel's pointer names, and each program is held to the size and SHA-256 its payload lists
before it is renamed into place. On beta and stable each program must also carry a valid
Authenticode signature of Ever Co. LTD. -Scope User (the default) installs for you, in
%LOCALAPPDATA%\Programs\Ever Fire, and needs no administrator. -Scope Machine installs in
%ProgramFiles%\Ever Fire, where only an administrator writes, and needs an elevated PowerShell.

Then `fire install` makes it an install: the state root, the install manifest, the per-user
service that starts Fire at sign-in (not with -NoService, nor for -Scope Machine).

It changes nothing else: your Path only with -AddToPath, and no setting.

-Uninstall first runs `fire uninstall` (the service, every setup taken back), then keeps the
helper if its ledger says a change it made is still on this machine, and removes the rest of what
the install placed. Your state root (models, settings, journals) is kept.

.PARAMETER Scope
User (the default) or Machine.

.PARAMETER Channel
stable, beta or edge (the one-line installer: default, the channel it is for).

.PARAMETER BaseUrl
Fetch releases from this address (https, or http on the loopback address).

.PARAMETER Unsigned
Install a build whose release.json is not signed by a key Fire trusts, or whose programs do not
carry the publisher's signature (for testing; each is said).

.PARAMETER NoService
Do not register the per-user service.

.PARAMETER AddToPath
Add the install folder to your own Path.

.PARAMETER Uninstall
Take back what Fire did, then remove what the install placed.
#>
[CmdletBinding()]
param(
    [ValidateSet('User', 'Machine')]
    [string] $Scope = 'User',
    [ValidateSet('', 'stable', 'beta', 'edge')]
    [string] $Channel = '',
    [string] $BaseUrl = '',
    [switch] $Unsigned,
    [switch] $NoService,
    [switch] $AddToPath,
    [switch] $Uninstall
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

# Stamped into a package (`cargo xtask package`).
$Target = '@TARGET@'
$Version = '@VERSION@'
# Stamped into the one-line installer of a channel (`cargo xtask stamp-installers`).
$StampedChannel = '@CHANNEL@'
$StampedBaseUrl = '@BASE_URL@'
# The publisher whose Authenticode signature the programs of `beta` and `stable` carry: the
# pipeline signs them on `stage` and `main` (D-F17-19). `edge` programs are not signed.
$Publisher = 'Ever Co. LTD'
$SignedChannels = @('beta', 'stable')
$Here = $PSScriptRoot

function Say([string] $Text) {
    Write-Host "install.ps1: $Text"
}

function Fail([string] $Text) {
    [Console]::Error.WriteLine("install.ps1: $Text")
    exit 1
}

$Identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$Administrator = ([Security.Principal.WindowsPrincipal] $Identity).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if ($Scope -eq 'Machine') {
    $Folder = Join-Path $env:ProgramFiles 'Ever Fire'
    if (-not $Administrator) {
        Fail '-Scope Machine needs an elevated PowerShell (Run as administrator)'
    }
} else {
    $Folder = Join-Path $env:LOCALAPPDATA 'Programs\Ever Fire'
}
$List = Join-Path $Folder 'installed.txt'
$Fire = Join-Path $Folder 'fire.exe'
$Helper = Join-Path $Folder 'fire-helper.exe'
# The programs and what release.json calls them.
$Programs = @(@('fire.exe', 'cli'), @('fire-helper.exe', 'helper'), @('fire-launch.exe', 'launcher'))

if ($Uninstall) {
    $Mode = 'uninstall'
} elseif (Test-Path -LiteralPath (Join-Path $Here 'release.json')) {
    $Mode = 'package'
    if ($Target.StartsWith('@')) {
        Fail 'this is the template in the repository; run the install.ps1 of a package'
    }
} else {
    $Mode = 'download'
    if ($StampedChannel.StartsWith('@')) {
        Fail 'this is the template in the repository; run the install.ps1 of a package, or the one-line installer of a channel'
    }
    if (-not $Channel) { $Channel = $StampedChannel }
    if (-not $BaseUrl) { $BaseUrl = $StampedBaseUrl }
    if (-not ($BaseUrl -match '^https://' -or $BaseUrl -match '^http://(127\.0\.0\.1|localhost|\[::1\])([:/]|$)')) {
        Fail '-BaseUrl must be https (plain http only on the loopback address)'
    }
    $BaseUrl = $BaseUrl.TrimEnd('/')
    # The operating system's architecture, not the process's: an x64 PowerShell on Windows on
    # ARM installs ARM64 (D-F17-30).
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    switch ($arch) {
        'X64' { $Target = 'x86_64-pc-windows-gnullvm' }
        'Arm64' { $Target = 'aarch64-pc-windows-gnullvm' }
        default { Fail "this installer is for x64 and ARM64 Windows, not $arch" }
    }
}

function Remove-FromPath {
    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $path) { return }
    $parts = @($path.Split(';') | Where-Object { $_ -and ($_ -ne $Folder) })
    if ($parts.Count -ne @($path.Split(';') | Where-Object { $_ }).Count) {
        [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
        Say "removed $Folder from your Path"
    }
}

function Get-Sha256([string] $Path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

# Renames a new program into place. A running one is renamed aside first: Windows lets a running
# program be renamed, never replaced.
function Install-Program([string] $From, [string] $Name) {
    $destination = Join-Path $Folder $Name
    $new = Join-Path $Folder ".$Name.new"
    Copy-Item -LiteralPath $From -Destination $new -Force
    if (Test-Path -LiteralPath $destination) {
        $aside = Join-Path $Folder (".$Name." + [DateTime]::UtcNow.ToString('yyyyMMddHHmmss') + '.old')
        Rename-Item -LiteralPath $destination -NewName (Split-Path -Leaf $aside)
    }
    Rename-Item -LiteralPath $new -NewName $Name
    Say "placed $destination"
    return $destination
}

# On `beta` and `stable` each program is held to its Authenticode signature: valid, and its
# signer's common name exactly $Publisher (D-F17-19). -Unsigned, for testing, says so and goes on.
function Test-Publisher([string] $Path, [string] $ReleaseChannel) {
    if ($SignedChannels -notcontains $ReleaseChannel) { return }
    $name = Split-Path -Leaf $Path
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    $signer = ''
    if ($signature.SignerCertificate) {
        $signer = $signature.SignerCertificate.GetNameInfo(
            [Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false)
    }
    if ($signature.Status -eq 'Valid' -and $signer -ceq $Publisher) { return }
    $found = "signature $($signature.Status)"
    if ($signer) { $found += ", signer $signer" }
    if ($Unsigned) {
        Say "$name is not signed by $Publisher ($found); installing it anyway, for testing (-Unsigned)"
        return
    }
    Fail "$name is not signed by $Publisher ($found); nothing was installed"
}

# 6. `fire install` makes the placed program an install (D-F17-31); 7. Path.
function Register([string] $ReleasePath, [string] $Installed) {
    $arguments = @('install', '--method', 'script', '--release', $ReleasePath)
    if ($Unsigned) { $arguments += '--unsigned' }
    if ($NoService -or $Scope -eq 'Machine') { $arguments += '--no-service' }
    if ($Scope -eq 'Machine') { $arguments += @('--scope', 'system') }
    & $Fire @arguments
    switch ($LASTEXITCODE) {
        0 { }
        48 { Say 'Fire is installed and its service is not: run fire service install when you can' }
        default { Fail "fire install ended with $LASTEXITCODE" }
    }
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $onPath = $userPath -and (@($userPath.Split(';')) -contains $Folder)
    if ($AddToPath -and -not $onPath) {
        $parts = @()
        if ($userPath) { $parts = @($userPath.Split(';') | Where-Object { $_ }) }
        [Environment]::SetEnvironmentVariable('Path', (($parts + $Folder) -join ';'), 'User')
        Say "added $Folder to your Path; a new terminal sees it"
    } elseif (-not $onPath) {
        Say "to run fire from any terminal, add $Folder to your Path, or install again with -AddToPath"
    }
    Say "installed Ever Fire $Installed for $Target"
    Say 'Fire comes as is, without any warranty, and you use it at your own risk'
}

function Install-Files {
    $manifestPath = Join-Path $Here 'release.json'
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    $present = @()
    foreach ($pair in $Programs) {
        $name = $pair[0]
        $kind = $pair[1]
        $entry = @($manifest.artifacts | Where-Object { $_.kind -eq $kind -and $_.target -eq $Target })
        $file = Join-Path $Here $name
        if ($entry.Count -ne 1) {
            if ($kind -eq 'launcher') { continue }
            Fail "release.json lists no $kind program for $Target"
        }
        if (-not (Test-Path -LiteralPath $file)) {
            Fail "$name is not beside install.ps1"
        }
        if ((Get-Sha256 $file) -ne $entry[0].sha256) {
            Fail "$name is not the file release.json lists (its SHA-256 differs); nothing was installed"
        }
        Test-Publisher $file $manifest.channel
        $present += $name
    }
    if (-not $manifest.signed) {
        if (-not $Unsigned) {
            Fail 'this build is not signed (release.json says signed: false), so it is not installable; -Unsigned installs it anyway, for testing'
        }
        Say "installing an unsigned build, for testing (-Unsigned): only the files' digests were checked"
    }

    New-Item -ItemType Directory -Force -Path $Folder | Out-Null
    $placed = @()
    foreach ($name in $present) {
        $placed += Install-Program (Join-Path $Here $name) $name
    }
    Copy-Item -LiteralPath $manifestPath -Destination (Join-Path $Folder 'release.json') -Force
    $placed += (Join-Path $Folder 'release.json')
    $placed += (Join-Path $Folder 'install.json')
    Set-Content -LiteralPath $List -Value $placed -Encoding UTF8
    Register (Join-Path $Folder 'release.json') $Version
}

function Install-Download {
    $work = Join-Path ([IO.Path]::GetTempPath()) ('ever-fire-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    try {
        Say "reading the newest $Channel release from $BaseUrl"
        $latest = Join-Path $work 'latest.json'
        Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/fire-$Channel/latest.json" -OutFile $latest
        $pointer = Get-Content -Raw -LiteralPath $latest | ConvertFrom-Json
        if ($pointer.channel -ne $Channel -or $pointer.product -ne 'ever-fire') {
            Fail "latest.json is not the pointer of $Channel"
        }
        $tag = $pointer.tag
        $releasePath = Join-Path $work 'release.json'
        $payloadPath = Join-Path $work 'release.payload.json'
        Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$tag/release.json" -OutFile $releasePath
        Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$tag/release.payload.json" -OutFile $payloadPath
        if ((Get-Sha256 $releasePath) -ne $pointer.release_sha256) {
            Fail "release.json of $tag is not the document latest.json names; nothing was installed"
        }
        $release = Get-Content -Raw -LiteralPath $releasePath | ConvertFrom-Json
        $payload = Get-Content -Raw -LiteralPath $payloadPath | ConvertFrom-Json
        if (-not $release.signed) {
            if (-not $Unsigned) {
                Fail "release $($release.version) is not signed, so it is not installable; -Unsigned installs it anyway, for testing"
            }
            Say 'installing an unsigned release, for testing (-Unsigned)'
        } else {
            # Windows has no tool for an Ed25519 signature: the digests are checked against a
            # manifest read over HTTPS from the release host, and fire install checks the
            # signature itself (D-F17-30).
            Say 'the programs are checked against a manifest read over HTTPS; fire install checks its signature'
        }

        New-Item -ItemType Directory -Force -Path $Folder | Out-Null
        $placed = @()
        foreach ($pair in $Programs) {
            $name = $pair[0]
            $kind = $pair[1]
            $entry = @($payload.artifacts | Where-Object { $_.kind -eq $kind -and $_.target -eq $Target })
            if ($entry.Count -ne 1) {
                if ($kind -eq 'launcher') { continue }
                Fail "release $($release.version) has no $kind program for $Target"
            }
            $listed = @($release.artifacts | Where-Object { $_.kind -eq $kind -and $_.target -eq $Target })
            if ($listed.Count -ne 1 -or $listed[0].sha256 -ne $entry[0].sha256) {
                Fail "release.json and its payload disagree about $($entry[0].file); nothing was installed"
            }
            $download = Join-Path $work $name
            Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$tag/$($entry[0].file)" -OutFile $download
            if ((Get-Item -LiteralPath $download).Length -ne $entry[0].bytes) {
                Fail "$($entry[0].file) is not the size release $($release.version) lists; nothing was installed"
            }
            if ((Get-Sha256 $download) -ne $entry[0].sha256) {
                Fail "$($entry[0].file) is not the file release $($release.version) lists (its SHA-256 differs); nothing was installed"
            }
            Test-Publisher $download $release.channel
        }
        foreach ($pair in $Programs) {
            $download = Join-Path $work $pair[0]
            if (Test-Path -LiteralPath $download) {
                $placed += Install-Program $download $pair[0]
            }
        }
        foreach ($name in @('release.json', 'release.payload.json')) {
            Copy-Item -LiteralPath (Join-Path $work $name) -Destination (Join-Path $Folder $name) -Force
            $placed += (Join-Path $Folder $name)
        }
        $placed += (Join-Path $Folder 'install.json')
        Set-Content -LiteralPath $List -Value $placed -Encoding UTF8
        Register (Join-Path $Folder 'release.json') $release.version
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Match fire-state's machine_data_path (D-F01-62). Even a shell known-folder lookup can
# expand SystemDrive from the caller. Accept only the machine's own drive or a local path.
function Resolve-MachineData([string] $Configured, [string] $Windows) {
    $path = $Configured.TrimEnd('\')
    if ($path -match '^%SystemDrive%\\') {
        if ($Windows -notmatch '^[a-z]:\\') { throw 'unknown Windows system drive' }
        $path = $Windows.Substring(0, 2) + $path.Substring('%SystemDrive%'.Length)
    }
    if ($path -notmatch '^[a-z]:\\[^%:/\x00]+$' -or
        ($path.Substring(3).Split('\') | Where-Object { $_ -in @('', '.', '..') } | Measure-Object).Count) {
        throw 'unknown Windows machine data folder'
    }
    return $path
}

function Get-MachineData {
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
        [Microsoft.Win32.RegistryHive]::LocalMachine, [Microsoft.Win32.RegistryView]::Registry64)
    $version = $profiles = $null
    try {
        $version = $base.OpenSubKey('SOFTWARE\Microsoft\Windows NT\CurrentVersion')
        $profiles = $version.OpenSubKey('ProfileList')
        $raw = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        return Resolve-MachineData $profiles.GetValue('ProgramData', $null, $raw) $version.GetValue('SystemRoot', $null, $raw)
    } finally {
        if ($profiles) { $profiles.Dispose() }
        if ($version) { $version.Dispose() }
        $base.Dispose()
    }
}

function Assert-LedgerItem($Item, [bool] $Directory) {
    if ($Item.PSIsContainer -ne $Directory -or ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "unexpected file type or link at $($Item.FullName)"
    }
    $owner = (Get-Acl -LiteralPath $Item.FullName).GetOwner([Security.Principal.SecurityIdentifier]).Value
    if ($owner -notin @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464') -and
        $owner -notmatch '^S-1-5-21-\d+-\d+-\d+-500$') {
        throw "unexpected owner at $($Item.FullName)"
    }
}

# Inspect the whole set before removing anything. No recursion, even in a folder that
# contains a foreign file. A missing folder needs no cleanup.
function Get-CheckedLedgerFolder {
    $folder = Get-MachineData
    foreach ($name in @('', 'Ever', 'Fire', 'helper')) {
        if ($name) { $folder = Join-Path $folder $name }
        if (-not (Test-Path -LiteralPath $folder)) { return }
        Assert-LedgerItem (Get-Item -LiteralPath $folder -Force) $true
    }
    foreach ($item in Get-ChildItem -LiteralPath $folder -Force) {
        if ($item.Name -notin @('ledger.jsonl', 'trust.json')) { throw "unexpected item in $folder" }
        Assert-LedgerItem $item $false
    }
    return $folder
}

function Uninstall-Files {
    if (-not (Test-Path -LiteralPath $List)) {
        Fail "nothing to uninstall: $List is not there"
    }

    # 1. What Fire did, taken back as the person: the service stopped and removed, every setup
    #    undone (the helper's changes through the helper, with the system's prompt).
    if (Test-Path -LiteralPath $Fire) {
        Say 'taking back what Ever Fire did: fire uninstall'
        & $Fire uninstall
        $status = $LASTEXITCODE
        if ($status -ne 0 -and $status -ne 3) {
            Fail "fire uninstall ended with $status; nothing was removed. What is left is listed above."
        }
    }

    # 2. Anything the helper did that is still on the machine keeps the helper: its ledger is
    #    the only record of how to undo it.
    $keepHelper = $true
    $ledgerFolder = $null
    if (Test-Path -LiteralPath $Helper) {
        & $Helper --open
        switch ($LASTEXITCODE) {
            0 {
                if ($Administrator) {
                    try {
                        $ledgerFolder = Get-CheckedLedgerFolder
                        $keepHelper = $false
                    } catch {
                        Say "helper and ledger kept: $_"
                    }
                } else {
                    $keepHelper = $false
                    Say "the machine ledger, if present, is kept; only an administrator may remove it"
                }
            }
            3 {
                $keepHelper = $true
                Say "the helper's ledger holds changes still on this machine (above): the helper is kept, so that they can be undone"
            }
            default {
                $keepHelper = $true
                Say "the helper's ledger could not be read: the helper is kept"
            }
        }
    }

    # 3. and 4. What the install placed, and what a swap renamed aside.
    foreach ($path in @(Get-Content -LiteralPath $List)) {
        if (-not $path) { continue }
        if ($keepHelper -and $path -eq $Helper) {
            Say "kept: $path"
            continue
        }
        if (Test-Path -LiteralPath $path) {
            Remove-Item -LiteralPath $path -Force
        }
    }
    Get-ChildItem -LiteralPath $Folder -Force -Filter '.*.old' -ErrorAction SilentlyContinue |
        Remove-Item -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $List -Force
    if ($ledgerFolder -and -not $keepHelper) {
        foreach ($name in @('ledger.jsonl', 'trust.json')) {
            $file = Join-Path $ledgerFolder $name
            if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force }
        }
        [IO.Directory]::Delete($ledgerFolder, $false)
    }
    if (-not (Get-ChildItem -LiteralPath $Folder -Force -ErrorAction SilentlyContinue)) {
        Remove-Item -LiteralPath $Folder -Force -ErrorAction SilentlyContinue
    }
    Remove-FromPath
    Say 'uninstalled Ever Fire. Your state root (models, settings, journals) is kept where it was.'
}

switch ($Mode) {
    'uninstall' { Uninstall-Files }
    'package' { Install-Files }
    'download' { Install-Download }
}
