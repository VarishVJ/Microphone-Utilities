param(
    [string]$Version = "",
    [string]$Configuration = "Release",
    [string]$AppExe = "",
    [string]$OutputDir = "",
    [string]$CustomActionDll = "",
    [switch]$SkipCustomActionBuild
)

$ErrorActionPreference = "Stop"

trap {
    $message = ($_.Exception.Message -replace "`r?`n", " ")
    Write-Host "::error title=WiX installer build failed::$message"
    exit 1
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

if ([string]::IsNullOrWhiteSpace($Version)) {
    $line = Select-String -Path (Join-Path $repoRoot "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw "Could not read version from Cargo.toml" }
    $Version = $line.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Invalid -Version '$Version': expected a numeric version like 0.9.4"
}

if ([string]::IsNullOrWhiteSpace($AppExe)) {
    $AppExe = Join-Path $repoRoot "target\release\microphone-utilities.exe"
}
if (-not (Test-Path -LiteralPath $AppExe)) {
    throw "Missing app executable: $AppExe. Build it first with: cargo build --release --locked --features tray"
}
$AppExe = (Resolve-Path $AppExe).Path

if ([string]::IsNullOrWhiteSpace($CustomActionDll)) {
    $CustomActionDll = Join-Path $repoRoot "installer\customaction\BrowseFolder.dll"
}
$CustomActionDir = Split-Path -Parent $CustomActionDll
if (-not (Test-Path -LiteralPath $CustomActionDir)) {
    New-Item -ItemType Directory -Force -Path $CustomActionDir | Out-Null
}

if (-not $SkipCustomActionBuild) {
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "The folder-picker custom action must be built on 64-bit Windows."
    }

    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere)) {
        throw "vswhere.exe was not found. Install Visual Studio (or Build Tools for Visual Studio) with the 'Desktop development with C++' workload."
    }
    $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $vsPath) {
        throw "MSVC C++ build tools were not found. Install the 'Desktop development with C++' workload in Visual Studio Installer."
    }
    $vcvars = Join-Path $vsPath "VC\Auxiliary\Build\vcvars64.bat"
    if (-not (Test-Path -LiteralPath $vcvars)) {
        throw "vcvars64.bat was not found under $vsPath"
    }

    $source = Join-Path $repoRoot "installer\customaction\BrowseFolder.c"
    if (-not (Test-Path -LiteralPath $source)) {
        throw "Missing custom action source: $source"
    }

    $cmdFile = Join-Path $env:TEMP ("mu-build-custom-action-" + [guid]::NewGuid().ToString("N") + ".cmd")
    $cmdLines = @(
        "@echo off",
        "call `"$vcvars`" >nul",
        "if errorlevel 1 exit /b 1",
        "pushd `"$CustomActionDir`"",
        "cl /nologo /LD /O2 /W4 /DUNICODE /D_UNICODE /Fe:`"$CustomActionDll`" `"$source`" /link /NOLOGO ole32.lib msi.lib shell32.lib uuid.lib user32.lib",
        "set MU_CA_RC=%ERRORLEVEL%",
        "popd",
        "exit /b %MU_CA_RC%"
    )
    Set-Content -LiteralPath $cmdFile -Value $cmdLines -Encoding ASCII
    try {
        & cmd.exe /d /c "`"$cmdFile`""
        if ($LASTEXITCODE -ne 0) {
            throw "Custom action build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Remove-Item -LiteralPath $cmdFile -Force -ErrorAction SilentlyContinue
        foreach ($extra in @("BrowseFolder.obj", "BrowseFolder.exp", "BrowseFolder.lib", "BrowseFolder.pdb")) {
            Remove-Item -LiteralPath (Join-Path $CustomActionDir $extra) -Force -ErrorAction SilentlyContinue
        }
    }
}

if (-not (Test-Path -LiteralPath $CustomActionDll)) {
    throw "Missing custom action DLL: $CustomActionDll"
}
$CustomActionDll = (Resolve-Path $CustomActionDll).Path

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot "target\wix"
}

$project = Join-Path $repoRoot "installer\MicrophoneUtilities.wixproj"
$buildArgs = @(
    "build",
    $project,
    "-c", $Configuration,
    "-p:Version=$Version",
    "-p:AppExe=$AppExe",
    "-p:CustomActionDll=$CustomActionDll",
    "-p:OutputPath=$($OutputDir.TrimEnd('\', '/'))/",
    "-p:AcceptEula=wix7"
)
& dotnet @buildArgs
if ($LASTEXITCODE -ne 0) {
    throw "WiX build failed with exit code $LASTEXITCODE"
}

$msi = Join-Path $OutputDir "microphone-utilities-v$Version-windows-x64.msi"
if (-not (Test-Path -LiteralPath $msi)) {
    throw "WiX build succeeded but the MSI was not found at $msi"
}
$hash = (Get-FileHash -LiteralPath $msi -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Output "Built $msi"
Write-Output "SHA256 $hash"
