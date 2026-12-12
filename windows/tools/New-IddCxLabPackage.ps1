[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SampleRoot,
    [Parameter(Mandatory)][string]$WdkPackages,
    [Parameter(Mandatory)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$sample = (Resolve-Path -LiteralPath $SampleRoot).Path
$packages = (Resolve-Path -LiteralPath $WdkPackages).Path
$build = Join-Path $sample 'video\IndirectDisplay\IddSampleDriver\x64\Release\IddSampleDriver'
$version = '10.0.28000.3231'
$sdk = Join-Path $packages "Microsoft.Windows.SDK.CPP.$version"
$wdk = Join-Path $packages "Microsoft.Windows.WDK.x64.$version"
$signTool = Join-Path $sdk 'c\bin\10.0.28000.0\x64\signtool.exe'
$inf2Cat = Join-Path $wdk 'c\bin\10.0.28000.0\x86\Inf2Cat.exe'
$requiredFiles = @($signTool, $inf2Cat, (Join-Path $build 'IddSampleDriver.inf'),
    (Join-Path $build 'IddSampleDriver.dll'))
foreach ($file in $requiredFiles) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
        throw "Required lab build input is missing: $file"
    }
}

$output = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
Copy-Item -LiteralPath ($requiredFiles | Select-Object -Last 2) -Destination $output
$binary = Join-Path $output 'IddSampleDriver.dll'
$catalog = Join-Path $output 'IddSampleDriver.cat'
$publicCertificate = Join-Path $output 'ZendenIddCxLab.cer'
$certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Zenden IddCx Lab' `
    -CertStoreLocation 'Cert:\CurrentUser\My' -HashAlgorithm SHA256 `
    -KeyExportPolicy NonExportable -NotAfter (Get-Date).AddDays(30)

try {
    # The catalog must cover the exact bytes of the embedded-signed DLL.
    & $signTool sign /fd SHA256 /s My /sha1 $certificate.Thumbprint $binary
    if ($LASTEXITCODE -ne 0) {
        throw 'SignTool failed to sign the lab DLL.'
    }
    & $inf2Cat "/driver:$output" /os:10_x64
    if ($LASTEXITCODE -ne 0) {
        throw 'Inf2Cat failed to generate the lab catalog.'
    }
    & $signTool sign /fd SHA256 /s My /sha1 $certificate.Thumbprint $catalog
    if ($LASTEXITCODE -ne 0) {
        throw 'SignTool failed to sign the lab catalog.'
    }

    foreach ($file in $binary, $catalog) {
        $signature = Get-AuthenticodeSignature -LiteralPath $file
        if ($signature.SignerCertificate.Thumbprint -ne $certificate.Thumbprint -or
            $signature.Status -in 'HashMismatch', 'NotSigned') {
            throw "The lab signature for '$file' failed validation."
        }
    }
    Export-Certificate -Cert $certificate -FilePath $publicCertificate | Out-Null
    Get-FileHash -LiteralPath ($binary, $catalog, (Join-Path $output 'IddSampleDriver.inf'), $publicCertificate)
}
finally {
    Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($certificate.Thumbprint)" -DeleteKey
}
