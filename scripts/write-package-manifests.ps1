# Generates winget and Scoop manifests for a built release from the templates
# in packaging/winget and packaging/scoop. The MSI and portable tray ZIP hashes
# are read from the packaged files, so the manifests match the published assets.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Msi,
    [Parameter(Mandatory = $true)][string]$TrayZip,
    [string]$OutputDir
)

$ErrorActionPreference = "Stop"

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Invalid -Version '$Version': expected a numeric version like 1.0.0"
}
if (-not (Test-Path -LiteralPath $Msi)) { throw "MSI not found: $Msi" }
if (-not (Test-Path -LiteralPath $TrayZip)) { throw "Tray ZIP not found: $TrayZip" }

$root = Split-Path -Parent $PSScriptRoot
if (-not $OutputDir) { $OutputDir = Join-Path $root "packaging" }
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

function Get-Sha256Lower {
    param([string]$Path)
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$tokens = @{
    "{{VERSION}}"     = $Version
    "{{MSI_SHA256}}"  = (Get-Sha256Lower $Msi)
    "{{TRAY_SHA256}}" = (Get-Sha256Lower $TrayZip)
}

function Expand-Template {
    param([string]$TemplatePath, [string]$DestPath)
    $text = Get-Content -LiteralPath $TemplatePath -Raw
    foreach ($key in $tokens.Keys) {
        $text = $text.Replace($key, $tokens[$key])
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($DestPath, $text, $utf8NoBom)
    Write-Host "Wrote $DestPath"
}

foreach ($template in Get-ChildItem -LiteralPath (Join-Path $root "packaging\winget") -Filter "*.yaml.in") {
    $name = $template.Name -replace '\.in$', ''
    Expand-Template -TemplatePath $template.FullName -DestPath (Join-Path $OutputDir $name)
}
foreach ($template in Get-ChildItem -LiteralPath (Join-Path $root "packaging\scoop") -Filter "*.json.in") {
    $name = $template.Name -replace '\.in$', ''
    Expand-Template -TemplatePath $template.FullName -DestPath (Join-Path $OutputDir $name)
}

Write-Host "winget and Scoop manifests generated for v$Version in $OutputDir"
