#requires -Version 7.4
# Build and sign one Release MSI. Move the package and feed to the offline
# release Mac for sign-feed.py. No feed private key is needed on Windows.
param(
    [Parameter(Mandatory)][version]$Version,
    [Parameter(Mandatory)][string]$Wix,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$PublishDirectory,
    [Parameter(Mandatory)][string]$Certificate
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$installer = Resolve-Path "$PSScriptRoot/../../../native/windows/installer"
& "$installer/build-msi.ps1" -Version $Version -Configuration Release -Wix $Wix -OutputDirectory $OutputDirectory
$out = Join-Path $OutputDirectory "$Version-Release"
$file = Join-Path $out "Muster-$Version-x64.msi"
$signer = [Security.Cryptography.X509Certificates.X509Certificate2]::new((Resolve-Path -LiteralPath $Certificate).Path)
signtool sign /sha1 $signer.Thumbprint /fd SHA256 /tr https://timestamp.digicert.com /td SHA256 $file
signtool verify /pa /all $file
New-Item -ItemType Directory -Path $PublishDirectory | Out-Null
Copy-Item -LiteralPath $file -Destination $PublishDirectory
$bootstrap = Join-Path $PublishDirectory "Install-MsiChannel-$Version.ps1"
Copy-Item -LiteralPath "$installer/Install-MsiChannel.ps1" -Destination $bootstrap
signtool sign /sha1 $signer.Thumbprint /fd SHA256 /tr https://timestamp.digicert.com /td SHA256 $bootstrap
signtool verify /pa /all $bootstrap
Copy-Item -LiteralPath "$out/sources" -Destination $PublishDirectory -Recurse
python "$PSScriptRoot/msi-feed.py" $PublishDirectory --version $Version
Write-Output "Sign msi.win-x64.json with sign-feed.py on the release Mac before publishing."
