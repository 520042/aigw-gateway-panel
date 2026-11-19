param(
  [int]$Port=8830,
  [switch]$Build,
  [string]$TargetDir=(Join-Path $env:USERPROFILE '.cache\gateway-next-recovery\target'),
  # Bind address. The default is loopback; anything else is a deliberate choice
  # to expose the console to another machine.
  [string]$ListenHost='127.0.0.1',
  # Extra host names the gateway will accept in the Host header. Required for
  # remote access: the gateway rejects a request whose Host is not on this list,
  # which is what stops a foreign page from driving a loopback admin API.
  [string[]]$AllowHost=@(),
  # Believe `X-Forwarded-Host` / `Forwarded` when deciding which host the request
  # named. Only correct when a proxy sits in front and rewrites Host: a tunnel
  # forwards to 127.0.0.1, so without this the console's own Origin can never
  # match the Host the gateway sees. Never enable it for direct exposure, since
  # then the header is whatever the caller typed.
  [switch]$TrustProxy
)
$ErrorActionPreference='Stop'
$project=Split-Path $PSScriptRoot -Parent
if ($Build) { & (Join-Path $PSScriptRoot 'build.ps1') -Task build -TargetDir $TargetDir }
$exe=Join-Path $TargetDir 'x86_64-pc-windows-msvc\debug\gatewayd.exe'
if (!(Test-Path $exe)) {throw 'Build first: scripts/build.ps1 -Task build'}
# Trusting the proxy header while bound to a loopback address is the tunnel case:
# the proxy is the only thing that can reach the port anyway.
if ($TrustProxy -and !$AllowHost.Count -and $ListenHost -eq '127.0.0.1') {
  Write-Host 'Note: -TrustProxy with a loopback bind; only the local proxy can reach this port.'
}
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
$remote = $ListenHost -ne '127.0.0.1'
if ($remote -and !$AllowHost.Count) {
  # A non-loopback bind with no allow-list is refused up front: the gateway would
  # start and then reject every request, which looks like a broken deployment.
  throw "Binding to $ListenHost needs -AllowHost with the name clients will use, e.g. -AllowHost 10.10.151.76"
}
$urlHost = if ($remote) { $ListenHost } else { '127.0.0.1' }
Write-Output "Preview http://${urlHost}:$Port/app/ (Ctrl+C stops this instance)"
Write-Output "Plugin catalog:   $pluginDir"
Write-Output "Provider catalog: $providerDir"
if ($remote) {
  Write-Output "Reachable from other machines at http://${urlHost}:$Port/app/ — the admin token is required."
  Write-Output "Windows Firewall must allow inbound TCP $Port; if it does not, run:"
  Write-Output "  New-NetFirewallRule -DisplayName 'gateway-next $Port' -Direction Inbound -Protocol TCP -LocalPort $Port -Action Allow -Profile Private,Domain"
}
$exitCode = 1
try {
  # Only the child inherits the temporary token; never put it on the command line.
  $env:GATEWAY_ADMIN_TOKEN = $token
  $cliArgs = @('--host', $ListenHost, '--port', "$Port", '--data-dir', $data, '--key-file', $key,
            '--plugin-dir', $pluginDir, '--provider-dir', $providerDir, '--demo')
  foreach ($hostName in $AllowHost) { $cliArgs += @('--allow-host', $hostName) }
  if ($TrustProxy) { $cliArgs += '--trust-proxy' }
  & $exe @cliArgs
  $exitCode = $LASTEXITCODE
} finally {
  $env:GATEWAY_ADMIN_TOKEN = $originalToken
  $token = $null
  $bytes = $null
}
exit $exitCode
