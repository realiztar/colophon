# Run only on the Windows release runner. The certificate is never written to disk.
param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = "Stop"
if (-not $env:WINDOWS_SIGNING_PFX) {
    Write-Warning "No signing certificate configured. $File will be unsigned."
    return
}
$certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
    [Convert]::FromBase64String($env:WINDOWS_SIGNING_PFX),
    $env:WINDOWS_SIGNING_PASSWORD,
    [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet
)
try {
    $result = Set-AuthenticodeSignature -FilePath $File -Certificate $certificate -HashAlgorithm SHA256 -TimestampServer "http://timestamp.digicert.com"
    if ($result.Status -ne "Valid" -or -not $result.TimeStamperCertificate) {
        throw "Signing $File failed. $($result.StatusMessage)"
    }
    $verified = Get-AuthenticodeSignature -FilePath $File
    if ($verified.Status -ne "Valid" -or $verified.SignerCertificate.Thumbprint -ne $certificate.Thumbprint) {
        throw "Signature validation failed for $File"
    }
} finally {
    $certificate.Dispose()
}
