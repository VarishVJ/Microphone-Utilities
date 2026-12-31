param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [Parameter(Mandatory = $true)]
    [string]$Exe,
    [Parameter(Mandatory = $true)]
    [string]$Msi,
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$OutputDir = ""
)

# Packages the two v1.2.1 release assets:
#   microphone-utilities-v<version>-windows-x64.msi  (installer)
#   microphone-utilities-v<version>-windows-x64.zip  (portable full app: window + tray)
# plus SHA256SUMS.txt and one .sha256 file per asset. No setup.exe, no
# separate tray/lean builds: the MSI installs the same full app and asks on
# first launch whether to use the full app, tray only, or background only.

$ErrorActionPreference = "Stop"

if ($Version -notmatch '^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$') {
    throw "Invalid -Version '$Version': expected semantic version like 1.2.1"
}

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $env:TEMP "mu_release_v$Version"
}

$Exe = (Resolve-Path $Exe).Path
$Msi = (Resolve-Path $Msi).Path
$RepoRoot = (Resolve-Path $RepoRoot).Path
$readme = Join-Path $RepoRoot "README.md"
$license = Join-Path $RepoRoot "LICENSE"
$thirdParty = Join-Path $RepoRoot "docs\THIRD_PARTY.md"
foreach ($p in @($readme, $license, $thirdParty)) {
    if (-not (Test-Path $p)) { throw "Missing required file: $p" }
}

if (Test-Path $OutputDir) { Remove-Item -Recurse -Force $OutputDir }
New-Item -ItemType Directory -Path $OutputDir | Out-Null
$stage = Join-Path $OutputDir "_stage"
New-Item -ItemType Directory -Path $stage | Out-Null

function Get-Sha256Lower([string]$Path) {
    return (Get-FileHash -Path $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-TextFile([string]$Path, [string[]]$Lines) {
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, (($Lines -join "`n") + "`n"), $utf8NoBom)
}

Copy-Item -LiteralPath $Exe -Destination (Join-Path $stage "microphone-utilities.exe")
Copy-Item -LiteralPath $readme -Destination (Join-Path $stage "README.md")
Copy-Item -LiteralPath $license -Destination (Join-Path $stage "LICENSE")
Copy-Item -LiteralPath $thirdParty -Destination (Join-Path $stage "THIRD_PARTY.md")
$inner = foreach ($name in @("microphone-utilities.exe", "README.md", "LICENSE", "THIRD_PARTY.md")) {
    $hash = Get-Sha256Lower (Join-Path $stage $name)
    "$hash  $name"
}
Write-TextFile (Join-Path $stage "SHA256SUMS.txt") ([string[]]$inner)

$zip = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64.zip"
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal
Remove-Item -Recurse -Force $stage

$msiDest = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64.msi"
Copy-Item -LiteralPath $Msi -Destination $msiDest -Force

$assets = @($msiDest, $zip)
$sums = New-Object System.Collections.Generic.List[string]
foreach ($asset in $assets) {
    $name = Split-Path $asset -Leaf
    $hash = Get-Sha256Lower $asset
    $line = "$hash  $name"
    $sums.Add($line)
    Write-TextFile "$asset.sha256" @($line)
}
Write-TextFile (Join-Path $OutputDir "SHA256SUMS.txt") ($sums.ToArray())

Write-Output "Release artifacts in $OutputDir"
Get-ChildItem $OutputDir | Sort-Object Name | ForEach-Object {
    "{0,12}  {1}" -f $_.Length, $_.Name
}
Write-Output ""
Get-Content (Join-Path $OutputDir "SHA256SUMS.txt")
