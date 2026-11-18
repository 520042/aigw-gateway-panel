param([int]$Port=8830, [switch]$Build, [string]$TargetDir=(Join-Path $env:USERPROFILE '.cache\gateway-next-recovery\target'))
$ErrorActionPreference='Stop'
$project=Split-Path $PSScriptRoot -Parent
if ($Build) { & (Join-Path $PSScriptRoot 'build.ps1') -Task build -TargetDir $TargetDir }
$exe=Join-Path $TargetDir 'x86_64-pc-windows-msvc\debug\gatewayd.exe'
if (!(Test-Path $exe)) {throw 'Build first: scripts/build.ps1 -Task build'}
$data=Join-Path $project '.local\data'
$key=Join-Path $project '.local\secrets\master.key'
# Without this the process loads only the compiled-in `openai-compatible`
# manifest and every other source renders as "adapter unavailable". That looks
# like a broken build rather than a missing flag, so passing it is not optional
# for a console preview. The catalog is a directory of manifest files; no
# plugin code is read.
$pluginDir=Join-Path $project 'examples\plugins'
if (!(Test-Path $pluginDir)) {throw "Plugin catalog is missing: $pluginDir"}
# Same reasoning as the plugin catalog: without this the console has no platforms
# to offer and every source must be typed from scratch.
$providerDir=Join-Path $project 'examples\providers'
if (!(Test-Path $providerDir)) {throw "Provider catalog is missing: $providerDir"}
$originalToken = $env:GATEWAY_ADMIN_TOKEN
$token = $originalToken
if ([string]::IsNullOrWhiteSpace($token)) {
  $bytes = New-Object byte[] 32
  $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
  try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
  $token = [System.BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant()
  Write-Output "Generated a temporary local admin token (this preview only; printed once): $token"
} else { Write-Output 'Using GATEWAY_ADMIN_TOKEN from the environment (not printing it).' }
Write-Output "Preview http://127.0.0.1:$Port/app/ (Ctrl+C stops this instance)"
Write-Output "Plugin catalog:   $pluginDir"
Write-Output "Provider catalog: $providerDir"
$exitCode = 1
try {
  # Only the child inherits the temporary token; never put it on the command line.
  $env:GATEWAY_ADMIN_TOKEN = $token
  & $exe --host 127.0.0.1 --port $Port --data-dir $data --key-file $key --plugin-dir $pluginDir --provider-dir $providerDir --demo
  $exitCode = $LASTEXITCODE
} finally {
  $env:GATEWAY_ADMIN_TOKEN = $originalToken
  $token = $null
  $bytes = $null
}
exit $exitCode
