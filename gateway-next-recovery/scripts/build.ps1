param(
  # `ui-audit` is separate from `verify`: it needs a *running* gateway and a
  # browser, and a gate that cannot run everywhere stops being run at all.
  [ValidateSet('verify','build','release','format','ui-audit')][string]$Task = 'verify',
  [switch]$Offline,
  [switch]$SkipWeb,
  [string]$TargetDir = (Join-Path $env:USERPROFILE '.cache\gateway-next-recovery\target'),
  # Where release bundles are written. Outside the repo by default so a build
  # never dirties the working tree.
  [string]$DistDir = (Join-Path $env:USERPROFILE '.cache\gateway-next-recovery\dist'),
  # Stop a running preview before linking. Windows refuses to replace gatewayd.exe
  # while it is mapped, and the failure reads as "access denied", not "the service
  # is running" — which sends you looking for a permissions problem that is not
  # there.
  [switch]$StopRunning,
  # Admin token for `ui-audit`, and the port it should talk to.
  [string]$AdminToken = '',
  [int]$Port = 0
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
if ($Task -eq 'ui-audit') {
  # Layout probes against a live gateway: overflow, covered controls, sibling
  # overlap, at a phone viewport and a desktop one. See UI-VERIFY.md.
  if (!$AdminToken) { throw 'Pass -AdminToken <token>; the audited page must be authenticated.' }
  $audit = Join-Path $project 'scripts\ui-audit.mjs'
  $targetPort = if ($Port -gt 0) { $Port } else { 18815 }
  foreach ($viewport in @(@(390, 844), @(1440, 900))) {
    & node $audit --port $targetPort --token $AdminToken --width $viewport[0] --height $viewport[1]
    if ($LASTEXITCODE -ne 0) { throw "UI audit failed at $($viewport[0])x$($viewport[1])." }
  }
  exit 0
}
if ($StopRunning) {
  $running = Get-Process gatewayd -ErrorAction SilentlyContinue
  if ($running) {
    $running | Stop-Process -Force
    # The OS releases the image handle slightly after the process exits; linking
    # immediately would still see the file as busy.
    Start-Sleep -Milliseconds 800
    Write-Host "Stopped $($running.Count) running gatewayd process(es) before linking."
  }
}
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
# The OpenAPI/Rust contract check used to live outside this gate, so it could fail
# while `verify` stayed green — a gate that reports success it did not earn is
# worse than no gate. It runs here, before the builds, so a drifted contract stops
# the pipeline rather than surfacing after a release bundle exists.
function Test-Contracts {
  $script = Join-Path $project 'scripts\contracts.mjs'
  if (!(Test-Path $script)) { throw 'scripts/contracts.mjs is missing' }
  & node $script
  if ($LASTEXITCODE -ne 0) { throw 'Contract check failed: mounted API paths or schema drift.' }
}
if ($Task -eq 'verify') {
  Test-Contracts
  Run-Cargo -Arguments @('fmt','--manifest-path',$manifest,'--all','--','--check')
  Run-Cargo (@('test') + $common)
  Run-Cargo (@('clippy') + $common + @('--all-targets','--','-D','warnings'))
}

if ($Task -eq 'release') {
  # A release bundle is only produced from a tree that passes the same gate.
  Test-Contracts
  Run-Cargo -Arguments @('fmt','--manifest-path',$manifest,'--all','--','--check')
  Run-Cargo (@('test') + $common)
  Run-Cargo (@('clippy') + $common + @('--all-targets','--','-D','warnings'))
  Run-Cargo (@('build','--release') + $common)

  # Version comes from the workspace manifest, so the bundle name can never
  # disagree with the binary that reports it in /api/v1/health.
  $version = (Select-String -Path $manifest -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
  if (!$version) { throw 'Could not read the workspace version from Cargo.toml' }
  if (!(Test-Path $DistDir)) { New-Item -ItemType Directory -Force -Path $DistDir | Out-Null }
  $name = "gateway-next-$version-win64"
  $stage = Join-Path $DistDir $name
  if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
  New-Item -ItemType Directory -Force -Path $stage | Out-Null

  $exe = Join-Path $TargetDir 'x86_64-pc-windows-msvc\release\gatewayd.exe'
  if (!(Test-Path $exe)) { throw "Release binary not found: $exe" }
  Copy-Item $exe (Join-Path $stage 'gatewayd.exe')
  # The M3 worker is a separate binary; gatewayd finds it next to itself.
  $hostExe = Join-Path $TargetDir 'x86_64-pc-windows-msvc/release/gateway-provider-host.exe'
  if (!(Test-Path $hostExe)) { throw "Release provider host not found: $hostExe" }
  Copy-Item $hostExe (Join-Path $stage 'gateway-provider-host.exe')
  # Deployment and operational files travel with the binary: a bundle without
  # them is not a deployable artifact.
  foreach ($file in 'README.md','OPERATIONS.md','REQUIREMENTS.md','SOURCE-MATRIX.md','ARCHITECTURE.md') {
    $source = Join-Path $project $file
    if (!(Test-Path $source)) { throw "Required document missing from the bundle: $file" }
    Copy-Item $source (Join-Path $stage $file)
  }
  Copy-Item (Join-Path $project 'deploy') (Join-Path $stage 'deploy') -Recurse
  Copy-Item (Join-Path $project 'scripts\backup.ps1') (Join-Path $stage 'backup.ps1')
  # The example adapter manifest is part of onboarding a reverse-proxy source.
  Copy-Item (Join-Path $project 'examples') (Join-Path $stage 'examples') -Recurse

  $commit = 'unknown'
  try { $commit = (& git -C $project rev-parse --short HEAD 2>$null) } catch { }
  $sha = (Get-FileHash (Join-Path $stage 'gatewayd.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
  $size = (Get-Item (Join-Path $stage 'gatewayd.exe')).Length
  $manifestLines = @(
    "gateway-next $version",
    "built_at: $((Get-Date).ToUniversalTime().ToString('o'))",
    "commit: $commit",
    "target: x86_64-pc-windows-msvc (release)",
    "gatewayd.exe: $size bytes, sha256 $sha",
    "gateway-provider-host.exe: standalone QuickJS worker; keep beside gatewayd",
    '',
    'Quick start (Windows):',
    '  1. set GATEWAY_ADMIN_TOKEN to at least 24 characters',
    '  2. .\gatewayd.exe --host 127.0.0.1 --port 8830 --data-dir .\data --key-file .\data\master.key',
    '  3. open http://127.0.0.1:8830/app/ and paste the token',
    '',
    'This build has NO real-platform acceptance: every integration test runs',
    'against local mocks. See SOURCE-MATRIX.md for what remains unverified.',
    'Backup/restore: .\backup.ps1 -Task backup|verify|restore (see deploy/DEPLOY.md).'
  )
  Set-Content -Path (Join-Path $stage 'BUILD-INFO.txt') -Value $manifestLines -Encoding UTF8

  $zip = Join-Path $DistDir "$name.zip"
  if (Test-Path $zip) { Remove-Item -Force $zip }
  Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -Force
  if (!(Test-Path $zip) -or (Get-Item $zip).Length -eq 0) { throw "Bundle not produced: $zip" }

  # Prove the archive is readable NOW, before any asynchronous at-rest policy
  # (some enterprise transparent-encryption agents rewrite .zip files a few
  # seconds after creation) can turn it into something only their client reads.
  # The staged folder is kept regardless, so a rewritten .zip never leaves the
  # operator without an artifact.
  $verifyDir = Join-Path ([System.IO.Path]::GetTempPath()) ('gateway-bundle-' + [guid]::NewGuid())
  try {
    try {
      Expand-Archive -Path $zip -DestinationPath $verifyDir -Force
    } catch {
      Write-Warning "The .zip could not be re-read: $($_.Exception.Message)"
      Write-Warning "Keeping the folder bundle instead: $stage"
      Write-Warning 'A transparent-encryption agent may be rewriting archives at rest; distribute the folder, or zip it on a host without that policy.'
      throw
    }
    $bundledExe = Join-Path $verifyDir 'gatewayd.exe'
    if (!(Test-Path $bundledExe)) { throw 'Bundle is missing gatewayd.exe after extraction' }
    $bundledSha = (Get-FileHash $bundledExe -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($bundledSha -ne $sha) { throw 'Extracted binary differs from the built binary' }
    foreach ($required in 'BUILD-INFO.txt','gateway-provider-host.exe','deploy\DEPLOY.md','backup.ps1','examples\plugins\client-reverse-proxy\plugin.toml') {
      if (!(Test-Path (Join-Path $verifyDir $required))) { throw "Bundle is missing $required" }
    }
  } finally {
    Remove-Item -Recurse -Force $verifyDir -ErrorAction SilentlyContinue
  }
  # Running the binary from the shipped folder proves the artifact starts.
  $reported = (& (Join-Path $stage 'gatewayd.exe') --version 2>&1 | Out-String).Trim()
  if ($LASTEXITCODE -ne 0) { throw "Packaged binary failed to run: $reported" }
  if ($reported -notmatch [regex]::Escape($version)) {
    throw "Packaged binary reports '$reported' but the bundle is version $version"
  }
  Write-Output "Bundle: $zip"
  Write-Output "Folder: $stage"
  Write-Output "  gatewayd.exe sha256 $sha ($size bytes)"
  Write-Output "  version $version, commit $commit, binary reports: $reported"
  exit 0
}

Run-Cargo (@('build') + $common)
Write-Output (Join-Path $TargetDir 'x86_64-pc-windows-msvc\debug\gatewayd.exe')
