$ErrorActionPreference = "Stop"

$Repo = "ehristoforu/23134421"
$RawBase = "https://raw.githubusercontent.com/$Repo/main"

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host "Elevating ramster installer..."
    $command = "irm '$RawBase/install.ps1' | iex"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    Start-Process powershell.exe -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -EncodedCommand $encoded"
    exit 0
}

$headers = @{
    "Accept" = "application/vnd.github+json"
    "User-Agent" = "ramster-installer"
}

if ($env:RAMSTER_VERSION) {
    $releaseUri = "https://api.github.com/repos/$Repo/releases/tags/$($env:RAMSTER_VERSION)"
} else {
    $releaseUri = "https://api.github.com/repos/$Repo/releases?per_page=1"
}

$release = Invoke-RestMethod -Uri $releaseUri -Headers $headers
if ($release -is [array]) {
    $release = $release | Select-Object -First 1
}

$asset = $release.assets | Where-Object { $_.name -eq "ramster.exe" } | Select-Object -First 1
if (-not $asset) {
    throw "No ramster.exe asset found in release $($release.tag_name). Run the Release Windows workflow first."
}

$installDir = Join-Path $env:ProgramFiles "ramster"
$exe = Join-Path $installDir "ramster.exe"
New-Item -ItemType Directory -Force $installDir | Out-Null

$service = Get-Service -Name "ramster" -ErrorAction SilentlyContinue
if ($service) {
    if ($service.Status -ne "Stopped") {
        Stop-Service -Name "ramster" -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path $exe) {
        & $exe service uninstall | Out-Null
    }
}

$temp = Join-Path $env:TEMP "ramster-install.exe"
Write-Host "Downloading ramster $($release.tag_name)"
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $temp -UseBasicParsing
Move-Item -Force $temp $exe

$machinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
if ($machinePath -notlike "*$installDir*") {
    [Environment]::SetEnvironmentVariable("Path", "$machinePath;$installDir", "Machine")
}
$env:Path = "$env:Path;$installDir"

if (-not (Test-Path (Join-Path $env:ProgramData "ramster\config.toml"))) {
    & $exe config init --system
}

& $exe service install
& $exe service start
Start-Sleep -Seconds 2

$runKey = "HKLM:\Software\Microsoft\Windows\CurrentVersion\Run"
$trayCommand = '"{0}" on --mode manual' -f $exe
Set-ItemProperty -Path $runKey -Name "ramster-tray" -Value $trayCommand
Start-Process -FilePath $exe -ArgumentList "on --mode manual" -WindowStyle Hidden

try {
    $startMenu = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\ramster.lnk"
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($startMenu)
    $shortcut.TargetPath = $exe
    $shortcut.IconLocation = $exe
    $shortcut.Description = "ramster memory guard"
    $shortcut.Save()
} catch {
    Write-Host "Start Menu shortcut skipped: $($_.Exception.Message)"
}

Write-Host ""
Write-Host "ramster $($release.tag_name) installed to $installDir"
Get-Service -Name "ramster" | Format-Table -AutoSize
Write-Host "Run: ramster status"
