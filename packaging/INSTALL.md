# Install the iEvolve CLI on Windows x64

Use PowerShell in a folder containing the ZIP and its matching `.sha256` file. The CLI needs Windows Credential Manager. Sandboxed commands require Windows 11 with MXC process containers, deny-path support, Windows PowerShell and a local NTFS profile. Update Windows and retry the live check if it fails. No Linux distribution, Docker or Python installation is required. Running the CLI needs no source checkout, Rust installation or desktop installer.

## Verify and extract

Use a trusted copy of the archive digest. A checksum detects changes but does not identify a publisher. Choose a new destination each time.

```powershell
$zip = 'ievolve-0.1.0-windows-x86_64.zip'
$digest = (Get-Content -Raw -LiteralPath "$zip.sha256").Split(' ')[0]
if ($digest -notmatch '^[0-9a-f]{64}$' -or (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash -ne $digest) {
    throw 'Archive checksum mismatch'
}
$install = Join-Path $PWD 'ievolve-cli'
if (Test-Path -LiteralPath $install) { throw 'Choose an empty destination' }
Expand-Archive -LiteralPath $zip -DestinationPath $install
$files = Get-Content -LiteralPath (Join-Path $install 'SHA256SUMS')
if ($files.Count -ne 8) { throw 'Incomplete manifest' }
foreach ($line in $files) {
    if ($line -notmatch '^([0-9a-f]{64})  ([a-zA-Z0-9.-]+)$') { throw 'Invalid manifest entry' }
    $file = Join-Path $install $Matches[2]
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $Matches[1]) {
        throw "File checksum mismatch for $file"
    }
}
$cli = Join-Path $install 'ievolve.exe'
& $cli --version
```

Keep `ievolve-host.exe` beside `ievolve.exe`. The native sandbox is included in the client. Do not copy helper scripts from older releases.

## Run a read-only task

Change to your project directory in the same PowerShell window. Use a disposable project with a short, non-sensitive README for the first check. Inspect the sandbox result before proceeding. A new project's `settings.enabled` is false even though the build includes learning.

```powershell
& $cli sandbox check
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

Compare `& $cli memory list`, `& $cli pack list` and `& $cli watch --json SESSION_ID` before and after the upgrade. Replace `SESSION_ID` with a recent saved session. Existing project settings persist. A draft still needs independent evaluation and interactive approval. Its benefit remains unproven.
