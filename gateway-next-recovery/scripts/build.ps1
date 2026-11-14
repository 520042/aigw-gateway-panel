param(
  [ValidateSet('verify','build','format')][string]$Task = 'verify',
  [switch]$Offline,
  [switch]$SkipWeb,
  [string]$TargetDir = (Join-Path $env:USERPROFILE '.cache\gateway-next-recovery\target')
)
$ErrorActionPreference = 'Stop'
$project = Split-Path $PSScriptRoot -Parent
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path $vswhere)) { throw 'Visual Studio Build Tools (C++ workload) is required.' }
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'No MSVC C++ toolchain found.' }
$devCmd = Join-Path $vs 'Common7\Tools\VsDevCmd.bat'
$envLines = & cmd.exe /d /s /c "call `"$devCmd`" -arch=x64 && set"
if ($LASTEXITCODE -ne 0) { throw 'Could not initialize MSVC environment.' }
foreach ($line in $envLines) { if ($line -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2], 'Process') } }
$env:CARGO_TARGET_DIR = $TargetDir
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
$manifest = Join-Path $project 'Cargo.toml'
$toolchain = '+stable-x86_64-pc-windows-msvc'
function Run-Cargo([string[]]$Arguments) {
  & $cargo $toolchain @Arguments
  if ($LASTEXITCODE -ne 0) { throw "Cargo failed: $($Arguments -join ' ')" }
}
if ($Task -eq 'format') { Run-Cargo -Arguments @('fmt','--manifest-path',$manifest,'--all'); exit 0 }
if (!$SkipWeb) {
  $web = Join-Path $project 'web-src'
  if (!(Test-Path (Join-Path $web 'node_modules'))) {
    & npm.cmd --prefix $web ci
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
  }
  foreach ($step in @('typecheck','test','build')) {
    & npm.cmd --prefix $web run $step
    if ($LASTEXITCODE -ne 0) { throw "Frontend $step failed." }
  }
}
$common = @('--manifest-path',$manifest,'--workspace','--target','x86_64-pc-windows-msvc','--locked')
if ($Offline) { $common += '--offline' }
if ($Task -eq 'verify') {
  Run-Cargo -Arguments @('fmt','--manifest-path',$manifest,'--all','--','--check')
  Run-Cargo (@('test') + $common)
  Run-Cargo (@('clippy') + $common + @('--all-targets','--','-D','warnings'))
}
Run-Cargo (@('build') + $common)
Write-Output (Join-Path $TargetDir 'x86_64-pc-windows-msvc\debug\gatewayd.exe')
