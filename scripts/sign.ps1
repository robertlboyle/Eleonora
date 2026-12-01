# Signs Windows programs and installers with Planet Networks' certificate, through Microsoft's
# Artifact Signing (Azure): the certificate never leaves Microsoft, signtool asks the
# YourSigningAccount account to sign each file. The publisher shows as Planet Networks, Inc.
#
#   .\scripts\sign.ps1 FILE [FILE ...]
#
# Needs, once per computer:
#   winget install Microsoft.Azure.ArtifactSigningClientTools   (the signing client)
#   winget install Microsoft.AzureCLI, then: az login           (as pat@example.com, who holds
#       the "Artifact Signing Certificate Profile Signer" role on the YourSigningAccount account)
#   signtool from the Windows SDK (Visual Studio Build Tools' C++ workload).
# The account's settings are in packaging\signing.json (not secret). Each signature is
# timestamped by Microsoft, so it stays valid after the short-lived certificate expires.
# ELEONORA_NO_SIGN=1 skips signing (a build on a computer without the tools); a release is
# never published unsigned.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'

if ($env:ELEONORA_NO_SIGN -eq '1') { Write-Output "Not signed (ELEONORA_NO_SIGN): $($Files -join ', ')"; exit 0 }

$root = Split-Path $PSScriptRoot
# the signing client signs in through the Azure CLI, which must be on PATH: a shell opened before
# it was installed, or the 32-bit PowerShell Inno Setup starts for Setup (where ProgramFiles is
# "Program Files (x86)": ProgramW6432 is the real one), doesn't have it (found by the PlanetPDF
# session, 2026-11-27)
if (-not (Get-Command az -ErrorAction SilentlyContinue)) {
    $programs = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
    $azDir = Join-Path $programs 'Microsoft SDKs\Azure\CLI2\wbin'
    if (-not (Test-Path (Join-Path $azDir 'az.cmd'))) { throw "The Azure CLI isn't installed (winget install Microsoft.AzureCLI, then az login)." }
    $env:PATH = "$azDir;$env:PATH"
}
$metadata = Join-Path $root 'packaging\signing.json'
$dlib = if ($env:ARTIFACT_SIGNING_DLIB) { $env:ARTIFACT_SIGNING_DLIB } else {
    Join-Path $env:LOCALAPPDATA 'Microsoft\MicrosoftArtifactSigningClientTools\Azure.CodeSigning.Dlib.dll'
}
if (-not (Test-Path $dlib)) { throw "The signing client isn't installed (winget install Microsoft.Azure.ArtifactSigningClientTools): $dlib" }
# the newest Windows SDK's x64 signtool (the client needs 10.0.22621 or newer)
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1 -ExpandProperty FullName
if (-not $signtool) { throw "signtool isn't installed (the Windows SDK, in Visual Studio Build Tools)." }

$n = 0
foreach ($file in $Files) {
    $n++
    if (-not (Test-Path $file)) { throw "Nothing to sign at $file" }
    Write-Output "Signing $n of $($Files.Count): $(Split-Path $file -Leaf)"
    & $signtool sign /q /fd SHA256 /tr 'http://timestamp.acs.microsoft.com' /td SHA256 /dlib $dlib /dmdf $metadata $file
    if ($LASTEXITCODE -ne 0) { throw "Signing $file failed (signed in with az login, and holding the signer role?)" }
    & $signtool verify /pa /q $file
    if ($LASTEXITCODE -ne 0) { throw "$file was signed but Windows doesn't accept the signature." }
}
