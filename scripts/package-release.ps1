param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [Parameter(Mandatory = $true)]
    [string]$TrayExe,
    [Parameter(Mandatory = $true)]
    [string]$LeanExe,
    [Parameter(Mandatory = $true)]
    [string]$SetupStub,
    [string]$Msi = "",
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$OutputDir = ""
)

$ErrorActionPreference = "Stop"

if ($Version -notmatch '^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$') {
    throw "Invalid -Version '$Version': expected semantic version like 0.9.0"
}

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $env:TEMP "opencode\mu_release_v$Version"
}

$TrayExe = (Resolve-Path $TrayExe).Path
$LeanExe = (Resolve-Path $LeanExe).Path
$SetupStub = (Resolve-Path $SetupStub).Path
if (-not [string]::IsNullOrWhiteSpace($Msi)) {
    $Msi = (Resolve-Path $Msi).Path
}
$RepoRoot = (Resolve-Path $RepoRoot).Path
$readme = Join-Path $RepoRoot "README.md"
$license = Join-Path $RepoRoot "LICENSE"
$thirdParty = Join-Path $RepoRoot "docs\THIRD_PARTY.md"
foreach ($p in @($readme, $license, $thirdParty)) {
    if (-not (Test-Path $p)) { throw "Missing required file: $p" }
}

if (Test-Path $OutputDir) { Remove-Item -Recurse -Force $OutputDir }
New-Item -ItemType Directory -Path $OutputDir | Out-Null
$stageRoot = Join-Path $OutputDir "_stage"
$trayStage = Join-Path $stageRoot "tray"
$leanStage = Join-Path $stageRoot "lean"
New-Item -ItemType Directory -Path $trayStage, $leanStage | Out-Null

function Get-Sha256Lower([string]$Path) {
    return (Get-FileHash -Path $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-TextFile([string]$Path, [string[]]$Lines) {
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, (($Lines -join "`n") + "`n"), $utf8NoBom)
}

function Write-InnerSums([string]$StageDir) {
    $lines = foreach ($name in @("microphone-utilities.exe", "README.md", "LICENSE", "THIRD_PARTY.md")) {
        $hash = Get-Sha256Lower (Join-Path $StageDir $name)
        "$hash  $name"
    }
    Write-TextFile (Join-Path $StageDir "SHA256SUMS.txt") ([string[]]$lines)
}

Copy-Item $TrayExe (Join-Path $trayStage "microphone-utilities.exe")
Copy-Item $LeanExe (Join-Path $leanStage "microphone-utilities.exe")
foreach ($stage in @($trayStage, $leanStage)) {
    Copy-Item $readme (Join-Path $stage "README.md")
    Copy-Item $license (Join-Path $stage "LICENSE")
    Copy-Item $thirdParty (Join-Path $stage "THIRD_PARTY.md")
    Write-InnerSums $stage
}

$trayZip = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64-tray.zip"
$leanZip = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64-lean.zip"
Compress-Archive -Path (Join-Path $trayStage "*") -DestinationPath $trayZip -CompressionLevel Optimal
Compress-Archive -Path (Join-Path $leanStage "*") -DestinationPath $leanZip -CompressionLevel Optimal

# Build the self-extracting setup EXE: compiled stub + uncompressed bundle + 24-byte footer.
Add-Type -TypeDefinition @"
public static class MuSetupCrc32 {
    static readonly uint[] Table = BuildTable();
    static uint[] BuildTable() {
        uint[] t = new uint[256];
        for (uint i = 0; i < 256; i++) {
            uint c = i;
            for (int k = 0; k < 8; k++) c = ((c & 1) != 0) ? (0xEDB88320u ^ (c >> 1)) : (c >> 1);
            t[i] = c;
        }
        return t;
    }
    public static uint Compute(byte[] data) {
        uint crc = 0xFFFFFFFFu;
        foreach (byte b in data) crc = Table[(crc ^ b) & 0xFF] ^ (crc >> 8);
        return crc ^ 0xFFFFFFFFu;
    }
}
"@

$entries = @(
    @{ Name = "microphone-utilities.exe"; Bytes = [System.IO.File]::ReadAllBytes($TrayExe) },
    @{ Name = "README.md"; Bytes = [System.IO.File]::ReadAllBytes($readme) },
    @{ Name = "LICENSE"; Bytes = [System.IO.File]::ReadAllBytes($license) },
    @{ Name = "THIRD_PARTY.md"; Bytes = [System.IO.File]::ReadAllBytes($thirdParty) }
)
$bundleStream = New-Object System.IO.MemoryStream
$bw = $null
try {
    $bw = New-Object System.IO.BinaryWriter($bundleStream)
    $bw.Write([System.Text.Encoding]::ASCII.GetBytes("MUPK0001"))
    $bw.Write([uint32]$entries.Count)
    foreach ($e in $entries) {
        $nameBytes = [System.Text.Encoding]::UTF8.GetBytes($e.Name)
        $bw.Write([uint32]$nameBytes.Length)
        $bw.Write($nameBytes)
        $bw.Write([uint64]$e.Bytes.Length)
        $bw.Write($e.Bytes)
    }
    $bw.Flush()
    $bundle = $bundleStream.ToArray()
} finally {
    if ($null -ne $bw) { $bw.Dispose() }
    $bundleStream.Dispose()
}
$crc = [MuSetupCrc32]::Compute($bundle)

$stubBytes = [System.IO.File]::ReadAllBytes($SetupStub)
if ($stubBytes.Length -ge 24 -and [System.Text.Encoding]::ASCII.GetString($stubBytes, $stubBytes.Length - 8, 8) -eq "MUSETUP1") {
    throw "Setup stub '$SetupStub' already ends with a payload footer; pass the compiled stub, not a packaged setup EXE"
}
$setupExe = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64-setup.exe"
$setupStream = [System.IO.File]::Create($setupExe)
try {
    $setupStream.Write($stubBytes, 0, $stubBytes.Length)
    $setupStream.Write($bundle, 0, $bundle.Length)
    $fw = New-Object System.IO.BinaryWriter($setupStream, [System.Text.Encoding]::ASCII, $true)
    try {
        $fw.Write([uint64]$bundle.Length)
        $fw.Write([uint32]$crc)
        $fw.Write([uint32]0)
        $fw.Write([System.Text.Encoding]::ASCII.GetBytes("MUSETUP1"))
        $fw.Flush()
    } finally {
        $fw.Dispose()
    }
} finally {
    $setupStream.Dispose()
}

Remove-Item -Recurse -Force $stageRoot

$assets = @($setupExe, $trayZip, $leanZip)
if (-not [string]::IsNullOrWhiteSpace($Msi)) {
    $msiDest = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64.msi"
    Copy-Item -LiteralPath $Msi -Destination $msiDest -Force
    $assets += $msiDest
}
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
