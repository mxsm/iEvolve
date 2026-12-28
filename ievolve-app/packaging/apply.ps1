# Compiled into the native application. All paths and the digest come from Rust.
$ErrorActionPreference = 'Stop'
$stage = [IO.Path]::GetFullPath($env:IEVOLVE_UPDATE_STAGE)
$root = [IO.Path]::GetFullPath($env:IEVOLVE_UPDATE_INSTALL)
$parentId = [int]$env:IEVOLVE_UPDATE_PARENT
$package = Join-Path $stage 'ievolve-setup.exe'
$marker = Join-Path $root 'ievolve.install'
$payload = @('ievolve-app.exe','ievolve-host.exe','ievolve.exe','ievolve.install','LICENSE','uninstall.exe',
    'linux\ievolve-host.py','linux\ievolve-agent.py','linux\ievolve-mcp.py')

function Assert-UpdatePath([string]$path) {
    $item = Get-Item -LiteralPath $path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link' }
}

if ((Split-Path -Parent $stage) -ne [IO.Path]::GetTempPath().TrimEnd('\') -or
    (Split-Path -Leaf $stage) -notmatch '^ievolve-update-[A-Za-z0-9_-]+$') { throw 'Unexpected staging directory' }
Assert-UpdatePath $stage
Assert-UpdatePath $package
$handle = [IO.File]::Open($package,'Open','Read','Read')
$backups = @{}
$restore = $false
$ok = $false
$failureCode = 1
try {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $hash = [BitConverter]::ToString($sha.ComputeHash($handle)).Replace('-','') }
    finally { $sha.Dispose() }
    if ($hash -ne $env:IEVOLVE_UPDATE_HASH) { throw 'Package changed' }
    if ($parentId -ne 0) {
        $owner = Get-Process -Id $parentId -ErrorAction SilentlyContinue
        if ($owner -and !$owner.WaitForExit(30000)) { throw 'Application still active' }
    }
    Assert-UpdatePath $root
    Assert-UpdatePath (Join-Path $root 'linux')
    foreach ($name in $payload) {
        $path = Join-Path $root $name
        Assert-UpdatePath $path
        try { $probe = [IO.File]::Open($path,'Open','ReadWrite','None') }
        catch [IO.IOException] { $failureCode = 32; throw }
        $probe.Dispose()
    }
    if ([IO.File]::ReadAllText($marker) -cne $env:IEVOLVE_UPDATE_ID) { throw 'Wrong installation' }
    foreach ($name in $payload) {
        $path = Join-Path $root $name
        $backup = Join-Path $stage ([IO.Path]::GetFileName($name) + '.previous')
        [IO.File]::Copy($path,$backup,$false)
        $backups[$path] = $backup
    }
    $restore = $true
    $process = Start-Process -FilePath $package -ArgumentList @('/UPDATE','/S','/NS',('/D=' + $root)) -WorkingDirectory $stage -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw 'Installer failed' }
    foreach ($name in $payload) { Assert-UpdatePath (Join-Path $root $name) }
    if ([IO.File]::ReadAllText($marker) -cne $env:IEVOLVE_UPDATE_ID) { throw 'Unexpected installation' }
    $restore = $false
    $ok = $true
} catch {
    $failure = 'Update stopped at line ' + $_.InvocationInfo.ScriptLineNumber + ' (' + $_.Exception.GetType().Name + ')'
    if ($process) { $failure += ' installer exit ' + $process.ExitCode }
    [Console]::Error.WriteLine($failure)
    if ($restore) {
        Assert-UpdatePath $root
        Assert-UpdatePath (Join-Path $root 'linux')
        foreach ($path in $backups.Keys) {
            if (Test-Path -LiteralPath $path) { Assert-UpdatePath $path }
            [IO.File]::Copy($backups[$path],$path,$true)
        }
        $restore = $false
    }
} finally {
    $handle.Dispose()
    if (!$restore) {
        foreach ($backup in $backups.Values) { [IO.File]::Delete($backup) }
        [IO.File]::Delete($package)
        [IO.Directory]::Delete($stage,$false)
    }
}
if (!$ok) { exit $failureCode }
