$ErrorActionPreference = 'Stop'
$bat = 'Vs' + 'DevCmd.bat'
$vc = Join-Path 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools' $bat
$lines = & cmd.exe /c "`"$vc`" -arch=x64 >nul && set"
foreach ($line in $lines) {
  if ($line -match '^([^=]+)=(.*)$') {
    Set-Item -Path "Env:$($matches[1])" -Value $matches[2].TrimEnd([char]13)
  }
}
$env:CARGO_TARGET_DIR = 'C:\Users\liang.zhao\AppData\Local\Temp\gw-t6-target'
Set-Location $PSScriptRoot
& 'C:\Users\liang.zhao\.cargo\bin\cargo.exe' '+stable-x86_64-pc-windows-msvc' build --target x86_64-pc-windows-msvc -p gatewayd -p gateway-provider-host
exit $LASTEXITCODE
