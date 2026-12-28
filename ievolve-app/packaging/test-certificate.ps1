# This disposable certificate is never imported into a Windows certificate store.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Installer
if ($file.Name -cne 'ievolve-setup.exe' -or $file.Directory.Name -cne 'signed' -or
    $file.Directory.Parent.Parent.FullName -ne [IO.Path]::GetTempPath().TrimEnd('\') -or
    $file.Directory.Parent.Name -notmatch '^ievolve-install-[A-Za-z0-9_-]+$' -or
    $file.LinkType -or $file.Directory.LinkType -or $file.Directory.Parent.LinkType) { throw 'Expected an isolated update test' }
$tool = Get-ChildItem -Path (Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin\*\x64\signtool.exe') |
    Sort-Object FullName | Select-Object -Last 1
if (!$tool) { throw 'Install the Windows SDK signing tools' }
$key = [Security.Cryptography.RSA]::Create(3072)
$pfx = Join-Path $file.Directory.FullName 'ephemeral.pfx'
if (Test-Path -LiteralPath $pfx) { throw 'Refusing to replace an existing certificate' }
try {
    $request = [Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=iEvolve disposable update test',$key,
        [Security.Cryptography.HashAlgorithmName]::SHA256,[Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $purposes = [Security.Cryptography.OidCollection]::new()
    $null = $purposes.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
    $request.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($purposes,$true))
    $now = [DateTimeOffset]::UtcNow
    $certificate = $request.CreateSelfSigned($now.AddMinutes(-1),$now.AddMinutes(30))
    [IO.File]::WriteAllBytes($pfx,$certificate.Export([Security.Cryptography.X509Certificates.X509ContentType]::Pfx,''))
    & $tool.FullName sign /q /fd SHA256 /f $pfx $file.FullName
    if ($LASTEXITCODE) { throw 'Test signing failed' }
    $signed = [Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($file.FullName)
    if ($signed.GetCertHashString() -ne $certificate.Thumbprint) { throw 'Unexpected signer' }
    Write-Output 'Applied a disposable Authenticode signature. Production trust is not established.'
} finally {
    $key.Dispose()
    if ($certificate) { $certificate.Dispose() }
    if ($signed) { $signed.Dispose() }
    if (Test-Path -LiteralPath $pfx) { Remove-Item -LiteralPath $pfx }
}
