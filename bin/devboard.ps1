$root = Split-Path -Parent $PSScriptRoot
$env:DEVBOARD_LAUNCHER = "$root/scripts/devboard"
$binary = $env:DEVBOARD_BINARY
if (-not $binary -or $binary -match '[\\/]plugins[\\/]data[\\/]devboard') {
    $version = (Select-String -Path $env:DEVBOARD_LAUNCHER -Pattern '^VERSION=(\S+)').Matches[0].Groups[1].Value
    $own = Get-ChildItem "$root/../../../../data/devboard*/devboard-$version.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($own) { $binary = $own.FullName }
}
if ($binary) { & $binary @args } else { & python "$root/skills/devboard/scripts/devboard.py" @args }
exit $LASTEXITCODE
