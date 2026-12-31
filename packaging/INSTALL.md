# Install the iEvolve CLI on Windows x64

Use PowerShell in a folder containing the ZIP and its matching `.sha256` file. The CLI needs Windows Credential Manager. Use Windows PowerShell and a local NTFS profile. Commands run with your account’s file and network access. No Linux distribution, Docker or Python installation is required. Running the CLI needs no source checkout, Rust installation or desktop installer.

## Verify and extract

Use a trusted copy of the archive digest. A checksum detects changes but does not identify a publisher. Choose a new destination each time.

```powershell
$cli = $null
$cli = & {
    $ErrorActionPreference = 'Stop'
    $zip = 'ievolve-0.1.0-windows-x86_64.zip'
    $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    if ((Get-Content -Raw -LiteralPath "$zip.sha256").TrimEnd() -cne "$digest  $zip") {
        throw 'Archive checksum mismatch'
    }
    $install = Join-Path $PWD 'ievolve-cli'
    if (Test-Path -LiteralPath $install) { throw 'Choose a new destination' }
    Expand-Archive -LiteralPath $zip -DestinationPath $install

    $expected = @('ievolve.exe', 'ievolve-host.exe', 'LICENSE', 'INSTALL.md', 'RELEASE-NOTES.md')
    $items = @(Get-ChildItem -Force -LiteralPath $install)
    if ($items.Count -ne ($expected.Count + 1)) { throw 'Unexpected archive contents' }
    foreach ($item in $items) {
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            ($item.Name -cne 'SHA256SUMS' -and $expected -cnotcontains $item.Name)) {
            throw 'Unexpected archive contents'
        }
    }
    $lines = @(Get-Content -LiteralPath (Join-Path $install 'SHA256SUMS'))
    if ($lines.Count -ne $expected.Count) { throw 'Incomplete manifest' }
    foreach ($name in $expected) {
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $install $name)).Hash.ToLowerInvariant()
        if ($lines -cnotcontains "$hash  $name") { throw "Invalid checksum entry for $name" }
    }
    Join-Path $install 'ievolve.exe'
}
```

Continue only if verification succeeded. Check the CLI version in the same PowerShell window.

```powershell
& $cli --version
```

Keep `ievolve-host.exe` beside `ievolve.exe`. Do not copy helper scripts from older releases.

## Run a read-only task

Change to a disposable project containing a short, non-sensitive README. Inspect verification inputs and configured program paths before enabling local commands. Background learning starts off.

```powershell
& $cli preflight --json
& $cli tools status
& $cli queue status
& $cli egress status
```

For OpenAI, use `& $cli login` interactively if the key is not already in the credential store. Review the disclosure before granting project access. The following task can incur charges. The final command returns this test project to local-only mode.

```powershell
& $cli egress allow openai
try {
    & $cli exec --json --permission-mode read-only --model gpt-6-luna --effort medium --max-usd 0.05 --max-turns 4 "Read README.md and return its first heading. Use only read. Do not delegate."
    if ($LASTEXITCODE -ne 0) { throw 'Task did not complete' }
} finally {
    & $cli egress local
}
```

## Upgrade

Close any clients working on the project. Keep your existing state directory, Windows user and credential store. Back up the state directory before upgrading. Extract the new version separately and run it in the **same project directory** with the same `IEVOLVE_HOME` if you previously set it. Opening a project may migrate its database. Do not downgrade a migrated database in place.

Use `& $cli tools status` to review the command PATH. Supply the full list of trusted installation directories when changing it, for example `& $cli tools set 'C:\Program Files\Git'`. Old tool selections are ignored. This list does not limit what a local process can read.

Compare `& $cli memory list`, `& $cli pack list` and `& $cli watch --json SESSION_ID` before and after the upgrade. Replace `SESSION_ID` with a recent saved session. Existing project settings persist. A draft still needs independent evaluation and interactive approval. Its benefit remains unproven.
