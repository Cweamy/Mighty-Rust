# Run locally against the verified release EXE. Upload both output files
# alongside the exact same EXE and checksum before publishing the draft.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][ValidatePattern('^[ -~]{1,42}$')][string] $Notes,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string] $ExpectedSha256
)
$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Executable
$version = $file.VersionInfo.ProductVersion
if ($file.Name -cne 'mighty-rust.exe' -or $version -cnotmatch '^\d+\.\d+\.\d+$' -or
    $file.Length -lt 1 -or $file.Length -gt 64MB -or $Notes.Trim() -cne $Notes -or !$Notes) {
    throw 'Invalid release executable or summary.'
}
$hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $ExpectedSha256) { throw 'Executable differs from the verified build.' }
$fields = @('mighty-update-v1', 'Cweamy/Mighty-Rust', 'stable', 'windows-x86_64',
    "v$version", $file.Name, $file.Length, $hash, $Notes, '')
$body = [Text.Encoding]::UTF8.GetBytes(($fields -join [char]10))
$key = [Security.Cryptography.CngKey]::Open('Cweamy.MightyRust.Update.v1')
try {
    $public = $key.Export([Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
    $source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../src/overlay/updates/mod.rs')
    $pin = [regex]::Match($source, 'const PIN: [^=]+= Some\(\[([\d,\s]+)\]\)').Groups[1].Value
    if (($pin -replace '\s','').TrimEnd(',') -cne ($public -join ',')) {
        throw 'Signing key does not match the updater public key.'
    }
    $signer = [Security.Cryptography.ECDsaCng]::new($key)
    try {
        $algorithm = [Security.Cryptography.HashAlgorithmName]::SHA256
        $signature = $signer.SignData($body, $algorithm)
        if ($signature.Length -ne 64 -or !$signer.VerifyData($body, $signature, $algorithm)) {
            throw 'Invalid update signature.'
        }
        [IO.File]::WriteAllBytes((Join-Path $file.DirectoryName 'mighty-update.txt'), $body)
        [IO.File]::WriteAllBytes((Join-Path $file.DirectoryName 'mighty-update.sig'), $signature)
    } finally { $signer.Dispose() }
} finally { $key.Dispose() }
