param(
  [ValidateSet('backup','restore','verify')][string]$Task = 'backup',
  # Defaults resolve against the layout this script is shipped in. In a source
  # checkout that is `<repo>/.local/...`; in a release bundle the script sits
  # beside `data/`, so the bundle's own data directory is used. Resolving this
  # once (instead of hardcoding `$PSScriptRoot\..\.local`) stops a bundle run
  # from silently operating on an unrelated `.local` outside the package.
  [string]$DataDir,
  [string]$KeyFile,
  [string]$BackupDir,
  [string]$Archive,
  # Only for machines without sqlite3.exe: copy DB/WAL/SHM files directly.
  # The caller takes responsibility for a stopped gateway; the archive is
  # marked so restore/verify can treat it with the appropriate suspicion.
  [switch]$AllowDirectCopy,
  # Keep the backup as a plain folder instead of a .zip, for hosts whose
  # transparent-encryption policy rewrites .zip archives at rest.
  [switch]$NoArchive
)
# Offline maintenance for a single-node gateway.
#
# A backup copies the SQLite database via VACUUM INTO, which produces a
# consistent snapshot even while the gateway is running, plus the credential key
# file. The key file is REQUIRED to decrypt stored upstream secrets: a database
# backup without it cannot be restored into a working gateway.
#
# Every failure mode fails closed: missing sqlite3, failed integrity checks,
# inconsistent archives and running gateways stop the script instead of
# producing a silent, unusable archive. Both artifacts contain secrets. Never
# commit, email or upload them.
$ErrorActionPreference = 'Stop'

# Two layouts ship this script, and they keep their state in different places:
#
#   release bundle  -> `data/`, `secrets/`, `backups/` beside the script
#   source checkout -> `.local/data`, `.local/secrets`, `.local/backups`
#
# The source-checkout half used to be wrong: this script defaulted to `repo/data`
# while `preview.ps1` runs the server against `repo/.local/data`. A default backup
# of a development instance therefore found nothing, or silently archived a
# *different* database that happened to sit in `repo/data`. A backup tool that
# picks the wrong source is worse than one that refuses.
$bundleLayout = Test-Path (Join-Path $PSScriptRoot 'data')
$projectRoot = if ($bundleLayout) { $PSScriptRoot } else { Join-Path $PSScriptRoot '..' }
$stateDir = if ($bundleLayout) { $projectRoot } else { Join-Path $projectRoot '.local' }
if (-not $DataDir) { $DataDir = Join-Path $stateDir 'data' }
if (-not $KeyFile) { $KeyFile = Join-Path $stateDir 'secrets\master.key' }
if (-not $BackupDir) { $BackupDir = Join-Path $stateDir 'backups' }

function Resolve-SqliteBin {
  $cmd = Get-Command sqlite3.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  return $null
}

function Assert-IntegrityOk {
  param([string]$DatabasePath, [string]$What)
  # PRAGMA integrity_check may print multiple lines; only "ok" passes. A
  # warning printed here used to be easy to miss - now it stops the script.
  # The sqlite3 CLI receives arguments in the console codepage and fails on
  # paths with characters outside it, so always hand it a path relative to the
  # file's own directory.
  Push-Location (Split-Path -Parent $DatabasePath)
  try {
    $output = (& $What (Split-Path -Leaf $DatabasePath) 'PRAGMA integrity_check;' 2>&1 | Out-String).Trim()
  } finally {
    Pop-Location
  }
  if ($output -ne 'ok') {
    throw "integrity_check on $DatabasePath failed: $output"
  }
  Write-Output "integrity_check: ok"
}

function Test-GatewayNotRunning {
  param([string]$Directory)
  # The run lock is an OS handle, not a marker file: its presence while a lock
  # would be acquirable means a gateway is live. Fail closed on ambiguity.
  $lock = Join-Path $Directory 'gatewayd.lock'
  if (Test-Path $lock) {
    try {
      $stream = [System.IO.File]::Open($lock, 'Open', 'ReadWrite', 'None')
      $stream.Close()
    } catch {
      throw "A gateway appears to be running (lock held: $lock). Stop it first."
    }
  }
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
  $directCopy = $false
  if ($sqlite) {
    # Run from inside the (freshly created, ASCII-named) backup folder and
    # reference the source database relatively: the sqlite3 CLI cannot open
    # arguments containing characters outside the console codepage, so the
    # project's non-ASCII path must never appear in an argument.
    Push-Location $folder
    try {
      $sourceRelative = Resolve-Path $db -Relative
      $vacuumOutput = & $sqlite $sourceRelative "VACUUM INTO 'gateway.sqlite';" 2>&1
    } finally {
      Pop-Location
    }
    if (!(Test-Path $snapshot) -or (Get-Item $snapshot).Length -eq 0) {
      $reason = ($vacuumOutput | Out-String).Trim()
      throw @"
Snapshot failed: $reason

A running gateway holds the database. Stop the gateway (Ctrl+C), then retry.
The WAL file is only safe to copy after a clean shutdown.
"@
    }
    # A snapshot that fails its own integrity check is worse than no snapshot.
    Assert-IntegrityOk -DatabasePath $snapshot -What $sqlite
  } elseif ($AllowDirectCopy) {
    # A direct copy of a live SQLite database is torn by definition. The run
    # lock proves whether a gateway holds this data directory right now.
    Test-GatewayNotRunning -Directory $DataDir
    Write-Warning 'sqlite3.exe not found: copying database files directly. The gateway was confirmed stopped (run lock not held).'
    Copy-Item $db $snapshot
    foreach ($suffix in '-wal', '-shm') {
      $side = "$db$suffix"
      if (Test-Path $side) { Copy-Item $side (Join-Path $folder "gateway.sqlite$suffix") }
    }
    $directCopy = $true
  } else {
    throw 'sqlite3.exe not found. Install it (or pass -AllowDirectCopy with the gateway stopped) so the backup is guaranteed consistent; refusing to write a silent, possibly torn archive.'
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
    direct_copy = $directCopy
    note = 'Contains encrypted upstream credentials. Keep private.'
  }
  $manifest | ConvertTo-Json | Set-Content (Join-Path $folder 'manifest.json') -Encoding UTF8
  if ($NoArchive) {
    # Loose-file backup. Some enterprise transparent-encryption agents re-write
    # .zip archives at rest into a form only their own clients can read; a plain
    # folder sidesteps that entirely and stays readable by ordinary tooling.
    Write-Output "Backup written (folder): $folder"
    Write-Output 'This folder contains secrets. Store it encrypted and offline.'
    return
  }
  $archivePath = "$folder.zip"
  Compress-Archive -Path (Join-Path $folder '*') -DestinationPath $archivePath -Force
  if (!(Test-Path $archivePath) -or (Get-Item $archivePath).Length -eq 0) {
    throw "Compress-Archive did not produce $archivePath"
  }
  # Verify the archive can be read back now, before any asynchronous
  # transparent-encryption policy has a chance to rewrite it at rest.
  $probe = Join-Path ([System.IO.Path]::GetTempPath()) ("gateway-zipcheck-" + [guid]::NewGuid())
  try {
    Expand-Archive -Path $archivePath -DestinationPath $probe -Force
    if (!(Test-Path (Join-Path $probe 'manifest.json'))) {
      throw 'Fresh archive is not readable (no manifest.json after extraction); do not trust it.'
    }
  } finally {
    Remove-Item -Recurse -Force $probe -ErrorAction SilentlyContinue
  }
  # The probe above runs immediately after writing, but a transparent-encryption
  # agent may rewrite the file afterwards. Observed on this machine: the finished
  # .zip came back with a `%TSD-Header-###%` prefix instead of the `PK` zip magic,
  # and Expand-Archive then reported "找不到中央目录结尾记录".
  #
  # Two traps to avoid here, both hit while writing this:
  #   1. Do NOT probe with Expand-Archive. On a rewritten archive it does not
  #      throw — it silently extracts nothing — so try/catch reports success on a
  #      file that is already unreadable. Check the magic bytes instead.
  #   2. The delay is not fixed. One run was still readable at t+0 and rewritten by
  #      t+2; another was already rewritten at t+0. A short settle retry therefore
  #      cannot *guarantee* anything, it only catches the delayed case.
  #
  # So the check is honest about what it can promise: it catches the common case
  # and it tells the operator exactly what to do when it does not. It never claims
  # an archive is durable when it cannot know that.
  function Test-ZipMagic([string]$Path) {
    if (!(Test-Path $Path)) { return $false }
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 4) { return $false }
    return ($bytes[0] -eq 0x50 -and $bytes[1] -eq 0x4B -and $bytes[2] -eq 0x03 -and $bytes[3] -eq 0x04)
  }
  $settled = $false
  foreach ($attempt in 1..3) {
    Start-Sleep -Milliseconds 1500
    if (Test-ZipMagic $archivePath) { $settled = $true; break }
  }
  if (!$settled) {
    # Keep the folder: it is the artifact that survives this policy.
    Write-Warning 'The .zip was rewritten on disk (no PK zip header); a transparent-encryption agent is encrypting archives at rest.'
    Write-Warning "Keeping the folder backup instead: $folder"
    Write-Warning 'Move that folder off this machine, or re-run with -NoArchive to skip the .zip entirely.'
    throw "Archive unreadable after settle: $archivePath"
  }
  Remove-Item -Recurse -Force $folder
  Write-Output "Backup written: $archivePath"
  Write-Output 'This archive contains secrets. Store it encrypted and offline.'
  # Say plainly what this check did not prove: the header was intact a few seconds
  # after writing, which is not a promise about tomorrow. On a host with an
  # at-rest encryption agent, verify the archive again before relying on it.
  Write-Output 'NOTE: read-back was confirmed seconds after writing. If this host has an at-rest encryption policy, run -Task verify before you depend on this archive.'
}

function Read-BackupManifest {
  param([string]$Staging)
  $manifestPath = Join-Path $Staging 'manifest.json'
  if (!(Test-Path $manifestPath)) { throw 'Archive has no manifest.json; refusing to trust an unidentified archive.' }
  $manifest = Get-Content $manifestPath -Raw | ConvertFrom-Json
  if ($manifest.database -ne 'gateway.sqlite') { throw "Archive declares an unexpected database name: $($manifest.database)" }
  return $manifest
}

function Get-BackupContents {
  # Materialize a backup into a staging directory. -Archive accepts either a
  # .zip or a plain backup folder (see -NoArchive).
  param([string]$Source, [string]$Prefix)
  if (!(Test-Path $Source)) { throw "Backup not found: $Source" }
  $staging = Join-Path ([System.IO.Path]::GetTempPath()) ("$Prefix-" + [guid]::NewGuid())
  if (Test-Path $Source -PathType Container) {
    Copy-Item $Source $staging -Recurse
  } else {
    Expand-Archive -Path $Source -DestinationPath $staging -Force
  }
  return $staging
}

function Get-RequiredSchemaVersion {
  # The schema version this build writes. Kept explicit so a database from a
  # different generation is never mistaken for a current one. Must match
  # MIGRATIONS.len() in crates/gateway-storage/src/migrations.rs.
  #
  # This number drifted: it stayed 13 after 014_source_provider and
  # 015_route_groups shipped, so every backup of a current database was refused
  # by `-Task restore` as "newer than this build". A recovery path that cannot
  # restore its own backup is worse than no recovery path; the restore exercise
  # in T0 is what caught it.
  return 46
}

function Get-DatabaseSchemaVersion {
  param([string]$DatabasePath, [string]$What)
  Push-Location (Split-Path -Parent $DatabasePath)
  try {
    return (& $What (Split-Path -Leaf $DatabasePath) 'PRAGMA user_version;' 2>&1 | Out-String).Trim()
  } finally {
    Pop-Location
  }
}

function Assert-SchemaVersionAcceptable {
  param([string]$Version)
  # Older is fine, newer is not.
  #
  # The gateway migrates an older database forward on startup, so a backup taken
  # before an upgrade is a legitimate thing to restore afterwards — insisting on
  # an exact match would break the single most common recovery scenario. A
  # NEWER database is the dangerous direction: this build cannot know what those
  # migrations added, so it refuses rather than opening data it does not
  # understand.
  $required = Get-RequiredSchemaVersion
  $parsed = 0
  if (-not [int]::TryParse($Version, [ref]$parsed)) {
    throw "Could not read the backup schema version ('$Version'); refusing to restore."
  }
  if ($parsed -gt $required) {
    throw "Backup schema version is $parsed, this build understands at most $required. Restore it with a newer build."
  }
  if ($parsed -lt $required) {
    Write-Output "Backup schema version is $parsed; this build is $required and will migrate the database forward on first start."
  }
}

function Assert-DatabaseUsable {
  param([string]$DatabasePath, [string]$What)
  # A 22-byte file passes nothing: enforce a plausible page-aligned size first,
  # then the SQLite header, then the integrity check, then the schema version.
  $info = Get-Item $DatabasePath
  if ($info.Length -lt 512) {
    throw "Not a usable SQLite database ($($info.Length) bytes): $DatabasePath"
  }
  $header = [System.IO.File]::ReadAllBytes($DatabasePath)[0..15]
  $magic = [System.Text.Encoding]::ASCII.GetString($header)
  if ($magic -ne 'SQLite format 3' + [char]0) {
    throw "File is not a SQLite database (bad header): $DatabasePath"
  }
  Assert-IntegrityOk -DatabasePath $DatabasePath -What $What
  Assert-SchemaVersionAcceptable (Get-DatabaseSchemaVersion -DatabasePath $DatabasePath -What $What)
  # Required data must exist, so an empty-but-valid database is not mistaken
  # for a successful restore. `&` returns an array of lines, so match per line.
  Push-Location (Split-Path -Parent $DatabasePath)
  try {
    $tables = @(& $What (Split-Path -Leaf $DatabasePath) "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('sources','access_keys','requests');" 2>&1 |
      ForEach-Object { "$_".Trim() })
  } finally {
    Pop-Location
  }
  foreach ($required in 'sources', 'access_keys', 'requests') {
    if ($tables -notcontains $required) {
      throw "Backup is missing the required table '$required'; refusing to publish it."
    }
  }
}

function Restore-Backup {
  if (!$Archive) { throw 'Pass -Archive <path to backup .zip or folder>' }
  New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
  # Held for the WHOLE restore: a pre-check alone leaves a window in which a
  # gateway could start and then be overwritten.
  Test-GatewayNotRunning -Directory $DataDir
  $lockPath = Join-Path $DataDir 'gatewayd.lock'
  $restoreLock = $null
  try {
    $restoreLock = [System.IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
  } catch {
    throw "Could not take the restore lock at $lockPath; a gateway may be starting."
  }
  try {
    if (Test-Path (Join-Path $DataDir 'gateway.sqlite')) {
      throw "Refusing to overwrite an existing database in $DataDir. Move it aside first."
    }
    # A stale sidecar from an unrelated database would be replayed on top of
    # the restored file by SQLite, silently yielding the wrong data.
    foreach ($stale in 'gateway.sqlite-wal', 'gateway.sqlite-shm') {
      if (Test-Path (Join-Path $DataDir $stale)) {
        throw "Target directory already contains $stale from another database; move it aside before restoring."
      }
    }
    $sqlite = Resolve-SqliteBin
    if (!$sqlite) {
      # Failing closed: without sqlite3 the archive cannot be validated, and an
      # unvalidated restore is how garbage databases get published.
      throw 'sqlite3.exe not found; the archive cannot be validated. Install sqlite3 and retry; refusing to publish an unverified database.'
    }
    $staging = Get-BackupContents -Source $Archive -Prefix 'gateway-restore'
    try {
      $db = Join-Path $staging 'gateway.sqlite'
      $wal = Join-Path $staging 'gateway.sqlite-wal'
      $shm = Join-Path $staging 'gateway.sqlite-shm'
      $key = Join-Path $staging 'master.key'
      $manifest = Read-BackupManifest -Staging $staging
      if (!(Test-Path $db)) { throw 'Archive has no gateway.sqlite' }
      $isWindows = [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform(
        [System.Runtime.InteropServices.OSPlatform]::Windows)
      if ($manifest.vault -eq 'windows-dpapi-machine-bound' -and !$isWindows) {
        throw 'This archive was created with Windows DPAPI-bound encryption. Its credentials can never decrypt on this platform; restore on the original machine and account instead.'
      }
      if ($manifest.key_file -and !(Test-Path $key)) {
        throw 'Archive declares a key file but master.key is missing; credentials would be unreadable'
      }
      $hasSidecars = (Test-Path $wal) -or (Test-Path $shm)
      if ($hasSidecars -and !$manifest.direct_copy) {
        throw 'Archive contains WAL/SHM sidecars without being marked direct_copy; refusing a suspicious archive.'
      }
      if ((Test-Path $wal) -xor (Test-Path $shm)) {
        throw 'Archive has only one of gateway.sqlite-wal / -shm; the pair must be restored together.'
      }
      # Fold any WAL content into the main file and drop the sidecars BEFORE
      # validating, so what gets published is exactly what got checked. This
      # also removes the "recorded hasSidecars but the check consumed them"
      # failure mode that used to leave a half-restored directory.
      if ($hasSidecars) {
        Push-Location $staging
        try {
          $checkpointOutput = & $sqlite 'gateway.sqlite' 'PRAGMA wal_checkpoint(TRUNCATE);' 2>&1
          $checkpointCode = $LASTEXITCODE
        } finally {
          Pop-Location
        }
        # Fail closed on a failed checkpoint. Deleting the sidecars after a
        # checkpoint that did not actually fold them would discard committed
        # transactions, so both the exit code and the sidecars must agree before
        # anything is removed.
        if ($checkpointCode -ne 0) {
          throw "WAL checkpoint failed (exit $checkpointCode): $checkpointOutput"
        }
        Remove-Item -Force $wal, $shm -ErrorAction SilentlyContinue
        if ((Test-Path $wal) -or (Test-Path $shm)) {
          throw 'Could not fold the WAL into the database; refusing to publish a partly-merged restore.'
        }
      }
      Assert-DatabaseUsable -DatabasePath $db -What $sqlite
      if (Test-Path $key) {
        if (Test-Path $KeyFile) {
          throw "Refusing to overwrite an existing key file at $KeyFile. Move it aside first if this restore is really meant to replace it."
        }
      }
      # ---- publish: only after every check passed ----------------------
      # Order matters. The database is staged under a temporary name and moved
      # into place, so an interrupted copy never leaves a truncated
      # `gateway.sqlite` where the gateway would try to open it. The key file is
      # written last: without it the restored database cannot decrypt anything,
      # so a run that dies before that point leaves the previous state usable
      # rather than a restore that looks complete but cannot work.
      $published = @()
      $temporary = @()
      try {
        $targetDb = Join-Path $DataDir 'gateway.sqlite'
        $stagedDb = "$targetDb.restoring"
        $temporary += $stagedDb
        Copy-Item $db $stagedDb
        Move-Item -Force $stagedDb $targetDb
        $published += $targetDb
        if (Test-Path $key) {
          New-Item -ItemType Directory -Force -Path (Split-Path $KeyFile -Parent) | Out-Null
          $stagedKey = "$KeyFile.restoring"
          $temporary += $stagedKey
          Copy-Item $key $stagedKey
          Move-Item -Force $stagedKey $KeyFile
          $published += $KeyFile
          Write-Output "Restored into $DataDir. Upstream credentials remain encrypted with the restored key."
        } else {
          Write-Output "Restored into $DataDir. Vault is OS-bound: credentials only decrypt on the original machine and account."
        }
      } catch {
        # Roll back what this run created, so a failure never leaves a
        # half-restored data directory behind.
        foreach ($path in $temporary) {
          Remove-Item -Force $path -ErrorAction SilentlyContinue
        }
        foreach ($path in $published) {
          Remove-Item -Force $path -ErrorAction SilentlyContinue
        }
        throw
      }
    } finally {
      Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
    }
  } finally {
    if ($restoreLock) { $restoreLock.Close() }
    Remove-Item -Force $lockPath -ErrorAction SilentlyContinue
  }
}

function Test-Backup {
  if (!$Archive) { throw 'Pass -Archive <path to backup .zip or folder>' }
  $staging = Get-BackupContents -Source $Archive -Prefix 'gateway-verify'
  try {
    $manifest = Read-BackupManifest -Staging $staging
    foreach ($required in 'gateway.sqlite', 'manifest.json') {
      if (!(Test-Path (Join-Path $staging $required))) { throw "Archive is missing $required" }
    }
    if ($manifest.key_file -and !(Test-Path (Join-Path $staging 'master.key'))) {
      throw 'Archive declares a key file but it is missing'
    }
    $sqlite = Resolve-SqliteBin
    if ($sqlite) {
      Assert-DatabaseUsable -DatabasePath (Join-Path $staging 'gateway.sqlite') -What $sqlite
      if ((Test-Path (Join-Path $staging 'gateway.sqlite-wal')) -and !$manifest.direct_copy) {
        throw 'Archive contains WAL/SHM without being marked direct_copy; refusing a suspicious archive.'
      }
    } else {
      # Failing closed: an archive whose integrity was never checked must not
      # leave this script claiming "verified".
      throw 'sqlite3.exe not found; integrity cannot be verified. Install sqlite3 and re-run verify before trusting this archive.'
    }
    $keyPath = Join-Path $staging 'master.key'
    if (Test-Path $keyPath) {
      $key = Get-Item $keyPath
      if ($key.Length -le 0) { throw 'master.key in the archive is empty' }
      Write-Output ("master.key present ({0} bytes)" -f $key.Length)
    } else {
      Write-Output ("vault: {0} (no key file expected)" -f $manifest.vault)
    }
    Write-Output 'Archive verified.'
  } finally {
    Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
  }
}

switch ($Task) {
  'backup'  { New-Backup }
  'restore' { Restore-Backup }
  'verify'  { Test-Backup }
}
