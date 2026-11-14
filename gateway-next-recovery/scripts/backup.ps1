param(
  [ValidateSet('backup','restore','verify')][string]$Task = 'backup',
  [string]$DataDir = (Join-Path $PSScriptRoot '..\.local\data'),
  [string]$KeyFile = (Join-Path $PSScriptRoot '..\.local\secrets\master.key'),
  [string]$BackupDir = (Join-Path $PSScriptRoot '..\.local\backups'),
  [string]$Archive
)
# Offline maintenance for a single-node gateway.
#
# A backup copies the SQLite database via VACUUM INTO, which produces a
# consistent snapshot even while the gateway is running, plus the credential key
# file. The key file is REQUIRED to decrypt stored upstream secrets: a database
# backup without it cannot be restored into a working gateway.
#
# Both artifacts contain secrets. Never commit, email or upload them.
$ErrorActionPreference = 'Stop'

function Resolve-SqliteBin {
  $candidates = @(
    "$env:USERPROFILE\.cargo\registry\src",
    "$env:LOCALAPPDATA\Programs"
  ) | Where-Object { Test-Path $_ }
  # Prefer a sqlite3 that ships with the OS image or PATH; fall back to none.
  $cmd = Get-Command sqlite3.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  return $null
}

function New-Backup {
  if (!(Test-Path $DataDir)) { throw "Data directory not found: $DataDir" }
  $db = Join-Path $DataDir 'gateway.sqlite'
  if (!(Test-Path $db)) { throw "Database not found: $db" }
  # On Windows the vault is DPAPI-protected and has no key file at all: the
  # ciphertext is bound to the machine/user, so a backup can only be restored on
  # the same account. Elsewhere a key file is mandatory and its absence means the
  # secrets are unrecoverable, which must fail loudly rather than silently produce
  # an unusable archive.
  $hasKeyFile = Test-Path $KeyFile
  $isWindows = [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform(
    [System.Runtime.InteropServices.OSPlatform]::Windows)
  if (!$hasKeyFile -and !$isWindows) {
    throw "Key file not found: $KeyFile. Stored upstream secrets cannot be recovered without it."
  }
  New-Item -ItemType Directory -Force -Path $BackupDir | Out-Null
  # A random suffix prevents two runs in the same second from sharing a folder
  # and corrupting each other's archive.
  $stamp = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + ([guid]::NewGuid().ToString('N').Substring(0, 6))
  $folder = Join-Path $BackupDir $stamp
  New-Item -ItemType Directory -Force -Path $folder | Out-Null

  # Copy a consistent snapshot. If the gateway is running, WAL mode still gives a
  # valid file copy only after a checkpoint, so prefer VACUUM INTO when available.
  $sqlite = Resolve-SqliteBin
  $snapshot = Join-Path $folder 'gateway.sqlite'
  if ($sqlite) {
    $snapshotPosix = $snapshot -replace '\\', '/'
    $vacuumOutput = & $sqlite $db "VACUUM INTO '$snapshotPosix';" 2>&1
    if (!(Test-Path $snapshot) -or (Get-Item $snapshot).Length -eq 0) {
      $reason = ($vacuumOutput | Out-String).Trim()
      throw @"
Snapshot failed: $reason

A running gateway holds the database. Stop the gateway (Ctrl+C), then retry.
The WAL file is only safe to copy after a clean shutdown.
"@
    }
  } else {
    Write-Output 'sqlite3.exe not found; copying database files directly. Stop the gateway first for a guaranteed consistent copy.'
    Copy-Item $db $snapshot
    foreach ($suffix in '-wal', '-shm') {
      $side = "$db$suffix"
      if (Test-Path $side) { Copy-Item $side (Join-Path $folder "gateway.sqlite$suffix") }
    }
  }
  if ($hasKeyFile) {
    Copy-Item $KeyFile (Join-Path $folder 'master.key')
  } else {
    Write-Output 'No key file: this vault uses OS-bound protection (Windows DPAPI). Restore only on the same machine and account.'
  }
  $manifest = [ordered]@{
    created_at = (Get-Date).ToUniversalTime().ToString('o')
    database = 'gateway.sqlite'
    key_file = $(if ($hasKeyFile) { 'master.key' } else { $null })
    vault = $(if ($hasKeyFile) { 'aes-256-gcm-key-file' } else { 'windows-dpapi-machine-bound' })
    note = 'Contains encrypted upstream credentials. Keep private.'
  }
  $manifest | ConvertTo-Json | Set-Content (Join-Path $folder 'manifest.json') -Encoding UTF8
  $archivePath = "$folder.zip"
  Compress-Archive -Path (Join-Path $folder '*') -DestinationPath $archivePath -Force
  if (!(Test-Path $archivePath) -or (Get-Item $archivePath).Length -eq 0) {
    throw "Compress-Archive did not produce $archivePath"
  }
  Remove-Item -Recurse -Force $folder
  Write-Output "Backup written: $archivePath"
  Write-Output 'This archive contains secrets. Store it encrypted and offline.'
}

function Restore-Backup {
  if (!$Archive) { throw 'Pass -Archive <path to backup .zip>' }
  if (!(Test-Path $Archive)) { throw "Archive not found: $Archive" }
  if (Test-Path (Join-Path $DataDir 'gateway.sqlite')) {
    throw "Refusing to overwrite an existing database in $DataDir. Move it aside first."
  }
  $staging = Join-Path ([System.IO.Path]::GetTempPath()) ("gateway-restore-" + [guid]::NewGuid())
  Expand-Archive -Path $Archive -DestinationPath $staging -Force
  try {
    $db = Join-Path $staging 'gateway.sqlite'
    $key = Join-Path $staging 'master.key'
    $manifest = Get-Content (Join-Path $staging 'manifest.json') -Raw | ConvertFrom-Json
    if (!(Test-Path $db)) { throw 'Archive has no gateway.sqlite' }
    if ($manifest.key_file -and !(Test-Path $key)) {
      throw 'Archive declares a key file but master.key is missing; credentials would be unreadable'
    }
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
    Copy-Item $db (Join-Path $DataDir 'gateway.sqlite')
    if (Test-Path $key) {
      New-Item -ItemType Directory -Force -Path (Split-Path $KeyFile -Parent) | Out-Null
      Copy-Item $key $KeyFile
      Write-Output "Restored into $DataDir. Upstream credentials remain encrypted with the restored key."
    } else {
      Write-Output "Restored into $DataDir. Vault is OS-bound: credentials only decrypt on the original machine and account."
    }
  } finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
  }
}

function Test-Backup {
  if (!$Archive) { throw 'Pass -Archive <path to backup .zip>' }
  $staging = Join-Path ([System.IO.Path]::GetTempPath()) ("gateway-verify-" + [guid]::NewGuid())
  Expand-Archive -Path $Archive -DestinationPath $staging -Force
  try {
    $manifest = Get-Content (Join-Path $staging 'manifest.json') -Raw | ConvertFrom-Json
    foreach ($required in 'gateway.sqlite', 'manifest.json') {
      if (!(Test-Path (Join-Path $staging $required))) { throw "Archive is missing $required" }
    }
    if ($manifest.key_file -and !(Test-Path (Join-Path $staging 'master.key'))) {
      throw 'Archive declares a key file but it is missing'
    }
    $sqlite = Resolve-SqliteBin
    if ($sqlite) {
      $check = & $sqlite (Join-Path $staging 'gateway.sqlite') 'PRAGMA integrity_check;'
      Write-Output "integrity_check: $check"
    } else {
      Write-Output 'sqlite3.exe not found; skipped integrity_check.'
    }
    $keyPath = Join-Path $staging 'master.key'
    if (Test-Path $keyPath) {
      $key = Get-Item $keyPath
      Write-Output ("master.key present ({0} bytes)" -f $key.Length)
    } else {
      Write-Output ("vault: {0} (no key file expected)" -f $manifest.vault)
    }
  } finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
  }
}

switch ($Task) {
  'backup'  { New-Backup }
  'restore' { Restore-Backup }
  'verify'  { Test-Backup }
}
