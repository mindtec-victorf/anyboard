$ErrorActionPreference = "Stop"
function Pick($value, $default) { if ($value) { $value } else { $default } }
$Repo = Pick $env:DEVBOARD_REPO "https://github.com/mindtec-victorf/anyboard"
$App  = Pick $env:DEVBOARD_INSTALL_DIR (Join-Path $env:LOCALAPPDATA "devboard\app")
$Bin  = Pick $env:DEVBOARD_BIN  (Join-Path $env:LOCALAPPDATA "devboard\bin")
$Releases = Pick $env:DEVBOARD_RELEASES "https://github.com/mindtec-victorf/anyboard/releases/download"

function Remove-Tree($path) {
  if (-not (Test-Path $path)) { return }
  $item = Get-Item $path -Force
  if ($item.LinkType) { $item.Delete() } else { Remove-Item -Recurse -Force $path }
}
function Remove-Install {
  if (-not (Test-Path $App)) { return }
  if (-not (Test-Path (Join-Path $App "scripts\devboard"))) { throw "devboard: $App exists and is not a devboard install; move it away and run this again" }
  Remove-Tree $App
}
function Get-Latest {
  try {
    $r = Invoke-WebRequest "$Repo/releases/latest" -UseBasicParsing
    $url = if ($r.BaseResponse.ResponseUri) { $r.BaseResponse.ResponseUri.AbsoluteUri } else { $r.BaseResponse.RequestMessage.RequestUri.AbsoluteUri }
    if ($url -match "/tag/(v[^/]+)$") { return $Matches[1] }
  } catch { Write-Verbose "$_" }
  if (Get-Command gh -ErrorAction SilentlyContinue) { gh release view -R mindtec-victorf/anyboard --json tagName -q .tagName }
}
function Get-Asset($name, $to) {
  try {
    Invoke-WebRequest "$Releases/v$version/$name" -OutFile $to -UseBasicParsing
  } catch {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "devboard: could not download $name of version $version; nothing was installed" }
    $dl = "$to.download"
    if (Test-Path $dl) { Remove-Item -Recurse -Force $dl }
    gh release download "v$version" -R mindtec-victorf/anyboard -p $name -D $dl
    if ($LASTEXITCODE -ne 0) { throw "devboard: could not download $name of version $version; nothing was installed" }
    Move-Item (Join-Path $dl $name) $to -Force
    Remove-Item -Recurse -Force $dl
  }
}

$ProgressPreference = "SilentlyContinue"
New-Item -ItemType Directory -Force -Path (Split-Path $App) | Out-Null
$want = $null
if ($env:DEVBOARD_SRC) {
  Remove-Tree $App
  New-Item -ItemType Junction -Path $App -Target $env:DEVBOARD_SRC | Out-Null
  $launcher = Get-Content (Join-Path $App "scripts\devboard")
  $version = (($launcher | Where-Object { $_ -like "VERSION=*" }) -replace "^VERSION=", "").Trim()
  $want = (($launcher | Where-Object { $_ -like "SHA256_x86_64_pc_windows_msvc=*" }) -replace "^SHA256_x86_64_pc_windows_msvc=", "").Trim()
} else {
  $version = "$(Pick $env:DEVBOARD_VERSION (Get-Latest))".Trim() -replace "^v", ""
  if (-not $version) { throw "devboard: could not find the latest published version at $Repo/releases (set DEVBOARD_VERSION to choose one); nothing was installed" }
  if ($version -notmatch "^\d+\.\d+\.\d+[0-9A-Za-z.-]*$") { throw "devboard: '$version' is not a version; nothing was installed" }
  $work = Join-Path ([IO.Path]::GetTempPath()) "devboard-$PID"
  Remove-Tree $work
  New-Item -ItemType Directory -Path $work | Out-Null
  try {
    $list = Join-Path $work "SHA256SUMS"
    Get-Asset "SHA256SUMS" $list
    $sums = @{}
    foreach ($line in Get-Content $list) {
      if ($line -match "^([0-9a-fA-F]{64})\s+\*?devboard-$([regex]::Escape($version))-(.+?)(\.exe)?$") { $sums["SHA256_" + ($Matches[2] -replace "-", "_")] = $Matches[1].ToLower() }
    }
    $want = $sums["SHA256_x86_64_pc_windows_msvc"]
    if (-not $want -and -not $env:DEVBOARD_BINARY) { throw "devboard: version $version has no Windows binary; set DEVBOARD_BINARY to a devboard.exe" }
    if ((Test-Path $App) -and (Get-Item $App -Force).LinkType) { Remove-Tree $App }
    if (Get-Command git -ErrorAction SilentlyContinue) {
      if (Test-Path (Join-Path $App ".git")) {
        git -C $App fetch -q --depth 1 $Repo "refs/tags/v$version"
        if ($LASTEXITCODE -eq 0) { git -C $App checkout -qf FETCH_HEAD }
      } else {
        Remove-Install
        git -c advice.detachedHead=false clone -q --depth 1 --branch "v$version" $Repo $App
      }
      if ($LASTEXITCODE -ne 0) { throw "devboard: git could not download v$version from $Repo; nothing was installed" }
    } else {
      $zip = Join-Path $work "tree.zip"
      Invoke-WebRequest "$Repo/archive/refs/tags/v$version.zip" -OutFile $zip -UseBasicParsing
      Expand-Archive $zip -DestinationPath (Join-Path $work "tree")
      $got = @(Get-ChildItem (Join-Path $work "tree") -Directory | Where-Object { Test-Path (Join-Path $_.FullName "scripts\devboard") })
      if ($got.Count -ne 1) { throw "devboard: the download has no scripts\devboard; nothing was installed" }
      Remove-Install
      Move-Item $got[0].FullName $App
    }
  } finally { Remove-Tree $work }
  $file = Join-Path $App "scripts\devboard"
  $pinned = foreach ($line in [IO.File]::ReadAllLines($file)) {
    if ($line -like "VERSION=*") { "VERSION=$version" }
    elseif ($line -match "^(SHA256_[a-z0-9_]+)=") { "$($Matches[1])=$($sums[$Matches[1]])" }
    else { $line }
  }
  [IO.File]::WriteAllText($file, ($pinned -join "`n") + "`n")
}

New-Item -ItemType Directory -Force -Path $Bin | Out-Null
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
  if (-not $want) { throw "devboard: this version has no Windows checksum yet; set DEVBOARD_BINARY to a devboard.exe" }
  $part = "$exe.part"
  Get-Asset "devboard-$version-x86_64-pc-windows-msvc.exe" $part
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
  Remove-Tree $link
  New-Item -ItemType Junction -Path $link -Target (Join-Path $App "skills\devboard") | Out-Null
  Write-Host "devboard: skill linked into $link"
}
if (Test-Path (Join-Path $HOME ".codex"))  { & $exe setup-agent codex }
if (Test-Path (Join-Path $HOME ".gemini")) { & $exe setup-agent gemini }
Write-Host "devboard: done. Per project: 'devboard setup-agent cursor|copilot|agents', then 'devboard init <id> --title ... --repo .'"
