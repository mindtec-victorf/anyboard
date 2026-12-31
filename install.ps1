$ErrorActionPreference = "Stop"
function Pick($value, $default) { if ($value) { $value } else { $default } }
$Repo = Pick $env:DEVBOARD_REPO "https://github.com/mindtec-victorf/anyboard"
$App  = Pick $env:DEVBOARD_INSTALL_DIR (Join-Path $env:LOCALAPPDATA "devboard\app")
$Bin  = Pick $env:DEVBOARD_BIN  (Join-Path $env:LOCALAPPDATA "devboard\bin")
$Releases = Pick $env:DEVBOARD_RELEASES "https://github.com/mindtec-victorf/anyboard/releases/download"

New-Item -ItemType Directory -Force -Path (Split-Path $App) | Out-Null
if ($env:DEVBOARD_SRC) {
  if (Test-Path $App) { Remove-Item -Recurse -Force $App }
  New-Item -ItemType Junction -Path $App -Target $env:DEVBOARD_SRC | Out-Null
} elseif (Get-Command git -ErrorAction SilentlyContinue) {
  if (Test-Path (Join-Path $App ".git")) {
    git -C $App pull --ff-only -q
  } else {
    if (Test-Path $App) {
      if (-not (Test-Path (Join-Path $App "scripts\devboard"))) { throw "devboard: $App exists and is not a devboard install; move it away and run this again" }
      Remove-Item -Recurse -Force $App
    }
    git clone -q --depth 1 $Repo $App
  }
  if ($LASTEXITCODE -ne 0) { throw "devboard: git could not download $Repo; nothing was installed" }
} else {
  $zip = Join-Path $env:TEMP "devboard-main.zip"
  Invoke-WebRequest "$Repo/archive/refs/heads/main.zip" -OutFile $zip -UseBasicParsing
  $tmp = Join-Path $env:TEMP "devboard-main"
  if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
  Expand-Archive $zip -DestinationPath $tmp
  $got = @(Get-ChildItem $tmp -Directory | Where-Object { Test-Path (Join-Path $_.FullName "scripts\devboard") })
  if ($got.Count -ne 1) { throw "devboard: the download has no scripts\devboard; nothing was installed" }
  if (Test-Path $App) {
    if (-not (Test-Path (Join-Path $App "scripts\devboard"))) { throw "devboard: $App exists and is not a devboard install; move it away and run this again" }
    Remove-Item -Recurse -Force $App
  }
  Move-Item $got[0].FullName $App
}

New-Item -ItemType Directory -Force -Path $Bin | Out-Null
$launcher = Get-Content (Join-Path $App "scripts\devboard")
$version = (($launcher | Where-Object { $_ -like "VERSION=*" }) -replace "^VERSION=", "").Trim()
$exe = Join-Path $Bin "devboard.exe"
Get-ChildItem $Bin -Filter "devboard.exe.old*" | Remove-Item -Force -ErrorAction SilentlyContinue
function Install-Exe($from) {
  $old = "$exe.old$PID"
  if (Test-Path $exe) { Move-Item $exe $old -Force }
  try { Move-Item $from $exe -Force } catch { if (Test-Path $old) { Move-Item $old $exe -Force }; throw }
  Remove-Item $old -Force -ErrorAction SilentlyContinue
  if (Test-Path $old) { Write-Host "devboard: the page or the app is still running the old version; close and open it to use the new one" }
}
if ($env:DEVBOARD_BINARY) {
  Copy-Item $env:DEVBOARD_BINARY "$exe.part" -Force
  Install-Exe "$exe.part"
} else {
  $want = (($launcher | Where-Object { $_ -like "SHA256_x86_64_pc_windows_msvc=*" }) -replace "^SHA256_x86_64_pc_windows_msvc=", "").Trim()
  if (-not $want) { throw "devboard: this version has no Windows checksum yet; set DEVBOARD_BINARY to a devboard.exe" }
  $part = "$exe.part"
  $asset = "devboard-$version-x86_64-pc-windows-msvc.exe"
  try {
    Invoke-WebRequest "$Releases/v$version/$asset" -OutFile $part -UseBasicParsing
  } catch {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "devboard: could not download $asset (a private repository needs the GitHub CLI, gh, logged in)" }
    $dl = "$exe.download"
    if (Test-Path $dl) { Remove-Item -Recurse -Force $dl }
    gh release download "v$version" -R mindtec-victorf/anyboard -p $asset -D $dl
    if ($LASTEXITCODE -ne 0) { throw "devboard: could not download $asset" }
    Move-Item (Join-Path $dl $asset) $part -Force
    Remove-Item -Recurse -Force $dl
  }
  if ((Get-FileHash $part -Algorithm SHA256).Hash.ToLower() -ne $want.ToLower()) {
    Remove-Item $part
    throw "devboard: the downloaded binary does not match its checksum; nothing was installed"
  }
  Install-Exe $part
}
$shim = Join-Path $Bin "devboard.cmd"
Set-Content -Path $shim -Encoding oem -Value @("@echo off", "`"$exe`" %*")
Set-Content -Path (Join-Path $Bin "anyboard.cmd") -Encoding oem -Value @("@echo off", "`"$exe`" %*")
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not (($userPath -split ";") -contains $Bin)) {
  [Environment]::SetEnvironmentVariable("Path", (($userPath, $Bin) | Where-Object { $_ }) -join ";", "User")
  Write-Host "devboard: added $Bin to your user PATH (open a new terminal)"
}
$env:Path = "$Bin;$env:Path"
Write-Host "devboard: CLI at $exe, also as 'anyboard' ($(& $exe version))"

foreach ($agentHome in @((Join-Path $HOME ".codex"), (Join-Path $HOME ".copilot"))) {
  if (-not (Test-Path $agentHome)) { continue }
  $skills = Join-Path $agentHome "skills"
  New-Item -ItemType Directory -Force -Path $skills | Out-Null
  $link = Join-Path $skills "devboard"
  if (Test-Path $link) { Remove-Item -Recurse -Force $link }
  New-Item -ItemType Junction -Path $link -Target (Join-Path $App "skills\devboard") | Out-Null
  Write-Host "devboard: skill linked into $link"
}
if (Test-Path (Join-Path $HOME ".codex"))  { & $exe setup-agent codex }
if (Test-Path (Join-Path $HOME ".gemini")) { & $exe setup-agent gemini }
Write-Host "devboard: done. Per project: 'devboard setup-agent cursor|copilot|agents', then 'devboard init <id> --title ... --repo .'"
