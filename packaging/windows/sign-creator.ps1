# SPDX-License-Identifier: Apache-2.0
# Run only on an approved Windows publisher runner with a non-exported signing key.
[CmdletBinding()]
param([Parameter(Mandatory, Position = 0)][string]$File)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$thumbprint = [string]$env:FIRE_CREATOR_PUBLISHER
$timestamp = [string]$env:FIRE_TIMESTAMP_URL
$tool = [string]$env:FIRE_SIGNTOOL
if ($thumbprint -notmatch '^[A-Fa-f0-9]{40}$') { throw 'Set the approved certificate thumbprint in FIRE_CREATOR_PUBLISHER.' }
if (-not [Uri]::IsWellFormedUriString($timestamp, [UriKind]::Absolute) -or
    ([Uri]$timestamp).Scheme -ne 'https' -or ([Uri]$timestamp).UserInfo) {
    throw 'Set an approved HTTPS RFC 3161 endpoint in FIRE_TIMESTAMP_URL.'
}
if (-not [IO.Path]::IsPathRooted($tool) -or -not (Test-Path -LiteralPath $tool -PathType Leaf)) {
    throw 'Set FIRE_SIGNTOOL to the absolute path of the Windows SDK SignTool.'
}
$inputFile = Get-Item -LiteralPath $File
if ($inputFile.PSIsContainer -or ($inputFile.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Expected a regular staged executable.'
}
$path = $inputFile.FullName
$cert = Get-Item -LiteralPath "Cert:\CurrentUser\My\$thumbprint"
if (-not $cert.HasPrivateKey -or $cert.NotAfter -le (Get-Date) -or $cert.NotBefore -gt (Get-Date)) {
    throw 'No currently valid publisher signing key is available.'
}
& $tool sign /sha1 $thumbprint /fd SHA256 /tr $timestamp /td SHA256 $path
if ($LASTEXITCODE -ne 0) { throw 'The Windows publisher could not sign the program.' }
& $tool verify /pa /all /tw $path
if ($LASTEXITCODE -ne 0) { throw 'The Windows publisher could not verify the timestamped program.' }
$sig = Get-AuthenticodeSignature -LiteralPath $path
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Thumbprint -ne $thumbprint -or
    $null -eq $sig.TimeStamperCertificate) {
    throw 'Publisher or timestamp mismatch.'
}
