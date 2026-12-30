param(
    [Parameter(Mandatory = $true)]
    [string]$Msi,
    [string]$Version = "",
    [string]$LogDir = ""
)

$ErrorActionPreference = "Stop"

trap {
    $message = ($_.Exception.Message -replace "`r?`n", " ")
    Write-Host "::error title=MSI installer test failed::$message"
    exit 1
}

$Msi = (Resolve-Path -LiteralPath $Msi).Path
if ([string]::IsNullOrWhiteSpace($LogDir)) {
    $LogDir = Join-Path $env:TEMP ("mu-msi-test-" + [guid]::NewGuid().ToString("N"))
}
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null

if ([string]::IsNullOrWhiteSpace($Version)) {
    $repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
    $line = Select-String -Path (Join-Path $repoRoot "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw "Could not read version from Cargo.toml" }
    $Version = $line.Matches[0].Groups[1].Value
}

function Invoke-Msi {
    param([string[]]$Arguments)
    $log = Join-Path $LogDir ("msiexec-" + [guid]::NewGuid().ToString("N") + ".log")
    $script:LastMsiLog = $log
    $argsWithLog = $Arguments + @("/l*v", $log)
    $proc = Start-Process -FilePath "msiexec.exe" -ArgumentList $argsWithLog -Wait -PassThru
    $proc.Refresh()
    $code = $proc.ExitCode
    if ($code -ne 0 -and $code -ne 3010) {
        $tail = ""
        if (Test-Path -LiteralPath $log) { $tail = (Get-Content -LiteralPath $log -Tail 40) -join "`n" }
        throw "msiexec $($Arguments -join ' ') failed with exit code $code.`n$tail"
    }
}

function Wait-PathGone {
    param([string]$Path, [int]$TimeoutSeconds = 45)
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Test-Path -LiteralPath $Path) -and ((Get-Date) -lt $deadline)) {
        Start-Sleep -Milliseconds 500
    }
    if (Test-Path -LiteralPath $Path) {
        $remaining = @(Get-ChildItem -LiteralPath $Path -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
        $logText = "no-log"
        if ($script:LastMsiLog -and (Test-Path -LiteralPath $script:LastMsiLog)) {
            $lines = @(Get-Content -LiteralPath $script:LastMsiLog -ErrorAction SilentlyContinue)
            $picked = @($lines | Where-Object { $_ -match "Return value 3|Installation success or error status|Product: |MainExecutable|INSTALLFOLDER|Note: 1: 2205|Note: 1: 2219|Note: 1: 2262|APPLY" } | Select-Object -Last 18)
            if ($picked.Count -eq 0) { $picked = @($lines | Select-Object -Last 12) }
            $logText = ($picked -join " || ")
            if ($logText.Length -gt 2500) { $logText = $logText.Substring($logText.Length - 2500) }
        }
        throw "Path was not removed: $Path (remaining: [$($remaining -join ', ')]; arp=$(($null -ne (Find-MsiProduct))); start=$(Test-Path -LiteralPath $startMenuLink); log=$logText)"
    }
}

function Find-MsiProduct {
    # Match only a Windows Installer product for this version; a legacy setup
    # install uses the same DisplayName but has no WindowsInstaller value.
    $roots = @(
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
    )
    foreach ($root in $roots) {
        if (-not (Test-Path -LiteralPath $root)) { continue }
        foreach ($key in Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue) {
            $props = Get-ItemProperty -LiteralPath $key.PSPath -ErrorAction SilentlyContinue
            if ($null -ne $props -and $props.DisplayName -eq "Microphone Utilities" -and
                $props.WindowsInstaller -eq 1 -and [string]$props.DisplayVersion -eq $Version) {
                $script:ProductCode = $key.PSChildName
                return $props
            }
        }
    }
    return $null
}

function Invoke-GuiExe {
    param([string]$FilePath, [string[]]$ArgumentList = @())
    $outFile = Join-Path $LogDir ("mu-out-" + [guid]::NewGuid().ToString("N") + ".txt")
    $errFile = Join-Path $LogDir ("mu-err-" + [guid]::NewGuid().ToString("N") + ".txt")
    $proc = Start-Process -FilePath $FilePath -ArgumentList $ArgumentList -Wait -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    $text = ""
    if (Test-Path -LiteralPath $outFile) { $text += Get-Content -LiteralPath $outFile -Raw -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $errFile) { $text += Get-Content -LiteralPath $errFile -Raw -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $outFile, $errFile -Force -ErrorAction SilentlyContinue
    return [pscustomobject]@{ ExitCode = $proc.ExitCode; Output = $text }
}

function Query-MsiTable {
    param($Database, [string]$Sql)
    $invoke = [System.Reflection.BindingFlags]::InvokeMethod
    $getProp = [System.Reflection.BindingFlags]::GetProperty
    $view = $Database.GetType().InvokeMember("OpenView", $invoke, $null, $Database, @($Sql))
    $view.GetType().InvokeMember("Execute", $invoke, $null, $view, $null)
    $rows = New-Object System.Collections.Generic.List[string]
    try {
        while ($true) {
            $record = $view.GetType().InvokeMember("Fetch", $invoke, $null, $view, $null)
            if ($null -eq $record) { break }
            $count = $record.GetType().InvokeMember("FieldCount", $getProp, $null, $record, $null)
            $values = for ($i = 1; $i -le $count; $i++) {
                $record.GetType().InvokeMember("StringData", $getProp, $null, $record, @($i))
            }
            $rows.Add(($values -join "`t"))
        }
    } finally {
        $view.GetType().InvokeMember("Close", $invoke, $null, $view, $null)
    }
    return $rows.ToArray()
}

function Get-MsiRows {
    param($Database, [string]$Sql)
    $result = @(Query-MsiTable $Database $Sql)
    return $result
}

# 1) Inspect MSI tables: WiX v7 UI, modern folder picker action, desktop option, shortcuts, per-user scope.
Write-Output "Checking MSI tables in $Msi"
$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $installer.GetType().InvokeMember("OpenDatabase", [System.Reflection.BindingFlags]::InvokeMethod, $null, $installer, @($Msi, 0))

$allDialogs = Get-MsiRows $db "SELECT ``Dialog`` FROM ``Dialog``"
if ($allDialogs -notcontains "MuInstallDirDlg") {
    $dialogSample = ($allDialogs | Select-Object -First 25) -join ", "
    throw "Custom destination dialog MuInstallDirDlg is missing. Dialog rows ($($allDialogs.Count)): [$dialogSample]."
}
if ($allDialogs -contains "BrowseDlg") { throw "Legacy folder-tree BrowseDlg should not be in the MSI" }

$allCustomActions = Get-MsiRows $db "SELECT ``Action``, ``Type``, ``Source``, ``Target`` FROM ``CustomAction``"
$caRows = @($allCustomActions | Where-Object { ($_ -split "`t")[0] -eq "MuBrowseForFolder" })
if ($caRows.Count -ne 1) { throw "Custom action MuBrowseForFolder is missing" }
$caFields = $caRows[0] -split "`t"
# Return="ignore" adds the continue-on-error flag (64) to the binary DLL type (1).
$caType = [int]$caFields[1]
if (($caType -band 1) -eq 0 -or $caFields[2] -ne "MuBrowseDll" -or $caFields[3] -ne "MuBrowseForFolder") {
    throw "Unexpected MuBrowseForFolder custom action row: $($caRows[0])"
}
$allBinaries = Get-MsiRows $db "SELECT ``Name`` FROM ``Binary``"
if ($allBinaries -notcontains "MuBrowseDll") { throw "Custom action DLL binary stream MuBrowseDll is missing" }

$allControlEvents = Get-MsiRows $db "SELECT ``Dialog_``, ``Control_``, ``Event``, ``Argument`` FROM ``ControlEvent``"
$browseEvents = @($allControlEvents | Where-Object {
    $f = $_ -split "`t"
    $f[0] -eq "MuInstallDirDlg" -and $f[1] -eq "Browse"
})
if ($browseEvents.Count -ne 1) {
    throw "Browse button event is missing on MuInstallDirDlg: $($browseEvents -join '; ')"
}
$browseFields = $browseEvents[0] -split "`t"
if ($browseFields[2] -ne "DoAction" -or $browseFields[3] -ne "MuBrowseForFolder") {
    throw "Browse button is not wired to MuBrowseForFolder: $($browseEvents -join '; ')"
}

$allProps = Get-MsiRows $db "SELECT ``Property``, ``Value`` FROM ``Property``"
$propMap = @{}
foreach ($row in $allProps) {
    $parts = $row -split "`t", 2
    $propMap[$parts[0]] = $parts[1]
}
if ($propMap["WIXUI_INSTALLDIR"] -ne "INSTALLFOLDER") { throw "Unexpected WIXUI_INSTALLDIR: $($propMap['WIXUI_INSTALLDIR'])" }
if ($propMap["DESKTOP_SHORTCUT"] -ne "0") { throw "Unexpected DESKTOP_SHORTCUT default: $($propMap['DESKTOP_SHORTCUT'])" }
# Scope="perUser" makes the package InstallPrivileges=limited (no ALLUSERS=1). The default
# install below also proves the per-user location under %LOCALAPPDATA% is used.
if ($propMap.ContainsKey("ALLUSERS") -and $propMap["ALLUSERS"] -eq "1") { throw "MSI is per-machine (ALLUSERS=1)" }
if ($propMap["ProductVersion"] -ne $Version) { throw "Unexpected ProductVersion: $($propMap['ProductVersion'])" }
if ($propMap["ProductName"] -ne "Microphone Utilities") { throw "Unexpected ProductName: $($propMap['ProductName'])" }
if ($propMap["ARPPRODUCTICON"] -ne "AppIcon.ico") { throw "Unexpected ARPPRODUCTICON: $($propMap['ARPPRODUCTICON'])" }
if ([string]::IsNullOrWhiteSpace($propMap["ARPCOMMENTS"])) { throw "ARPCOMMENTS is missing" }
$allIcons = Get-MsiRows $db "SELECT ``Name`` FROM ``Icon``"
if ($allIcons -notcontains "AppIcon.ico") { throw "Icon table is missing AppIcon.ico: $($allIcons -join ', ')" }
# ProductCode is resolved from the installed product's registry key when found.
$script:ProductCode = ([string]$propMap["ProductCode"]).Trim()
if (-not [string]::IsNullOrWhiteSpace($script:ProductCode) -and
    $script:ProductCode -notmatch '^\{[0-9A-Fa-f-]{36}\}$') {
    throw "Unexpected MSI ProductCode: $($script:ProductCode)"
}

$shortcuts = Get-MsiRows $db "SELECT ``Shortcut``, ``Directory_``, ``Name``, ``Target`` FROM ``Shortcut``"
function Get-ShortcutLongName {
    param([string]$Name)
    if ($Name -match "\|") { return ($Name -split "\|")[-1] }
    return $Name
}
$startShortcut = @($shortcuts | Where-Object {
    $f = $_ -split "`t"
    $f[1] -eq "ProgramMenuFolder" -and (Get-ShortcutLongName $f[2]) -eq "Microphone Utilities"
})
$desktopShortcut = @($shortcuts | Where-Object {
    $f = $_ -split "`t"
    $f[1] -eq "DesktopFolder" -and (Get-ShortcutLongName $f[2]) -eq "Microphone Utilities"
})
if ($startShortcut.Count -ne 1) { throw "Start Menu shortcut row is missing: $($shortcuts -join '; ')" }
if ($desktopShortcut.Count -ne 1) { throw "Desktop shortcut row is missing: $($shortcuts -join '; ')" }
$allComponents = Get-MsiRows $db "SELECT ``Component``, ``Condition`` FROM ``Component``"
$desktopComponents = @($allComponents | Where-Object { ($_ -split "`t")[0] -eq "DesktopShortcut" })
if ($desktopComponents.Count -ne 1 -or $desktopComponents[0] -notmatch "DESKTOP_SHORTCUT") {
    throw "Desktop shortcut component is not conditional on DESKTOP_SHORTCUT: $($desktopComponents -join '; ')"
}

$startMenuDir = [Environment]::GetFolderPath("Programs")
$desktopDir = [Environment]::GetFolderPath("Desktop")
$startMenuLink = Join-Path $startMenuDir "Microphone Utilities.lnk"
$desktopLink = Join-Path $desktopDir "Microphone Utilities.lnk"
$defaultDir = Join-Path $env:LOCALAPPDATA "Programs\Microphone Utilities"

function Assert-Installed {
    param([string]$Dir, [bool]$ExpectDesktop)
    foreach ($name in @("microphone-utilities.exe", "README.md", "LICENSE", "THIRD_PARTY.md", ".mu-install")) {
        if (-not (Test-Path -LiteralPath (Join-Path $Dir $name))) { throw "Installed file missing: $Dir\$name" }
    }
    $markerText = (Get-Content -LiteralPath (Join-Path $Dir ".mu-install") -Raw).Trim()
    if ($markerText -ne "msi") { throw "MSI install marker has an unexpected value: '$markerText'" }
    if (-not (Test-Path -LiteralPath $startMenuLink)) { throw "Start Menu shortcut missing: $startMenuLink" }
    if ($ExpectDesktop) {
        if (-not (Test-Path -LiteralPath $desktopLink)) { throw "Desktop shortcut missing: $desktopLink" }
    } elseif (Test-Path -LiteralPath $desktopLink) {
        throw "Desktop shortcut exists but DESKTOP_SHORTCUT was not enabled: $desktopLink"
    }
    $arp = Find-MsiProduct
    if ($null -eq $arp) { throw "Microphone Utilities is not registered in Installed apps / Add or Remove Programs" }
    if ($arp.DisplayVersion -ne $Version) { throw "ARP DisplayVersion mismatch: $($arp.DisplayVersion)" }
    if ($arp.Publisher -ne "VarishVJ") { throw "ARP Publisher mismatch: $($arp.Publisher)" }
    if ([string]::IsNullOrWhiteSpace($arp.UninstallString)) { throw "ARP entry has no UninstallString" }
    $versionResult = Invoke-GuiExe -FilePath (Join-Path $Dir "microphone-utilities.exe") -ArgumentList @("--version")
    if ($versionResult.ExitCode -ne 0) { throw "Installed executable --version failed with exit code $($versionResult.ExitCode)" }
    if (-not $versionResult.Output.Contains($Version)) { throw "Installed executable reported an unexpected version: $($versionResult.Output)" }
}

function Assert-Uninstalled {
    param([string]$Dir)
    if (Test-Path -LiteralPath $Dir) { throw "Install directory still exists after uninstall: $Dir" }
    if (Test-Path -LiteralPath $startMenuLink) { throw "Start Menu shortcut still exists after uninstall" }
    if (Test-Path -LiteralPath $desktopLink) { throw "Desktop shortcut still exists after uninstall" }
    if ($null -ne (Find-MsiProduct)) { throw "Installed apps entry still exists after uninstall" }
}

# Clean any previous per-user install of this exact MSI product from an earlier failed run.
if ($null -ne (Find-MsiProduct)) {
    Invoke-Msi @("/x", $script:ProductCode, "/qn", "/norestart")
    Wait-PathGone $defaultDir
}

Write-Output "MSI table checks passed."

# Clear any leftover Desktop shortcut preference so the default install test is clean.
Remove-ItemProperty -Path "HKCU:\Software\Microphone Utilities\Installer" -Name "DesktopShortcut" -ErrorAction SilentlyContinue

# 2) Default silent install (per-user LocalAppData, Start Menu shortcut, no Desktop shortcut), then uninstall.
Write-Output "Testing default silent install and uninstall"
Invoke-Msi @("/i", "`"$Msi`"", "/qn", "/norestart")
Assert-Installed -Dir $defaultDir -ExpectDesktop $false
Invoke-Msi @("/x", "`"$Msi`"", "/qn", "/norestart")
Wait-PathGone $defaultDir
Assert-Uninstalled -Dir $defaultDir

# 3) Custom install directory + optional Desktop shortcut, then uninstall.
$customDir = Join-Path $env:TEMP "mu-msi-custom-install"
if (Test-Path -LiteralPath $customDir) { Remove-Item -LiteralPath $customDir -Recurse -Force }
Write-Output "Testing custom install directory and Desktop shortcut option"
Invoke-Msi @("/i", "`"$Msi`"", "/qn", "/norestart", "INSTALLFOLDER=`"$customDir`"", "DESKTOP_SHORTCUT=1")
Assert-Installed -Dir $customDir -ExpectDesktop $true
if (Test-Path -LiteralPath $defaultDir) { throw "Default directory was created during a custom-directory install: $defaultDir" }
Invoke-Msi @("/x", "`"$Msi`"", "/qn", "/norestart")
Wait-PathGone $customDir
Assert-Uninstalled -Dir $customDir

# 4) Existing Desktop shortcut preference is kept on a later install/upgrade that does not pass DESKTOP_SHORTCUT.
Write-Output "Testing Desktop shortcut preference persistence"
if (Test-Path -LiteralPath $desktopLink) { Remove-Item -LiteralPath $desktopLink -Force }
New-Item -Path "HKCU:\Software\Microphone Utilities\Installer" -Force | Out-Null
New-ItemProperty -Path "HKCU:\Software\Microphone Utilities\Installer" -Name "DesktopShortcut" -PropertyType DWord -Value 1 -Force | Out-Null
Invoke-Msi @("/i", "`"$Msi`"", "/qn", "/norestart")
Assert-Installed -Dir $defaultDir -ExpectDesktop $true
Invoke-Msi @("/x", "`"$Msi`"", "/qn", "/norestart")
Wait-PathGone $defaultDir
Assert-Uninstalled -Dir $defaultDir
Remove-ItemProperty -Path "HKCU:\Software\Microphone Utilities\Installer" -Name "DesktopShortcut" -ErrorAction SilentlyContinue
if (Test-Path -LiteralPath $desktopLink) { Remove-Item -LiteralPath $desktopLink -Force }

Remove-Item -LiteralPath $LogDir -Recurse -Force -ErrorAction SilentlyContinue
Write-Output "MSI installer checks passed for v$Version."
