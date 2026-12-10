# Build, sign and publish one release of the Windows Installer servicing
# channel (ADR 0360, ADR 0418): the baseline MSI for new machines, and one
# cumulative patch per supported baseline, listed in the signed feed.
#
# MUSTER_SIGN_TEMPLATE is the release signing provider's command with {{file}}
# for the path, for example a SignTool call that selects the token-held
# certificate and an RFC 3161 timestamp server. MUSTER_RELEASE_KEY is the
# offline P-256 feed key. Neither key leaves its token or file.
param(
  [Parameter(Mandatory=$true)][string]$Stage,          # extracted, verified portable ZIP
  [Parameter(Mandatory=$true)][string]$Certificate,    # the signer's public DER .cer
  [Parameter(Mandatory=$true)][string]$Wix,            # WiX 3.14 bin directory
  [Parameter(Mandatory=$true)][string]$OutputDirectory,
  [Parameter(Mandatory=$true)][string]$PublishDirectory,
  [string[]]$Baseline = @()                            # retained baseline build outputs
)
$ErrorActionPreference = 'Stop'
if (!$env:MUSTER_RELEASE_KEY -or !$env:MUSTER_SIGN_TEMPLATE -or $env:MUSTER_SIGN_TEMPLATE -notmatch '\{\{file\}\}') {
  throw 'Feed signing key and a Windows signing template with {{file}} required'
}
$installer = Resolve-Path "$PSScriptRoot/../../../native/windows/installer"
$version = (Get-Content -Raw -LiteralPath "$Stage/release.json" | ConvertFrom-Json).version
function Sign([string]$file) {
  $command = $env:MUSTER_SIGN_TEMPLATE.Replace('{{file}}', '"' + $file + '"')
  cmd.exe /d /c $command
  if ($LASTEXITCODE -ne 0) { throw "Signing failed: $file" }
  signtool verify /pa /all $file
  if ($LASTEXITCODE -ne 0) { throw "Signature verification failed: $file" }
}
New-Item -ItemType Directory -Force -Path $PublishDirectory | Out-Null
$out = "$OutputDirectory/baseline"
python "$installer/build-msi.py" --stage $Stage --certificate $Certificate --wix $Wix --output $out
if ($LASTEXITCODE -ne 0) { throw 'MSI build failed' }
Sign "$out/Muster-$version-x64.msi"
foreach ($previous in $Baseline) {
  $from = (Get-Content -Raw -LiteralPath "$previous/baseline.json" | ConvertFrom-Json).version
  $out = "$OutputDirectory/from-$from"
  python "$installer/build-msi.py" --stage $Stage --certificate $Certificate --wix $Wix --output $out --baseline $previous
  if ($LASTEXITCODE -ne 0) { throw "Patch build from $from failed" }
  $patch = "$out/Muster-$version-from-$from-x64.msp"
  Sign $patch
  Copy-Item -LiteralPath $patch -Destination $PublishDirectory
}
Copy-Item -LiteralPath "$OutputDirectory/baseline/Muster-$version-x64.msi" -Destination $PublishDirectory
python "$PSScriptRoot/msi-feed.py" $PublishDirectory --version $version
if ($LASTEXITCODE -ne 0) { throw 'MSI feed failed' }
python "$PSScriptRoot/sign-feed.py" "$PublishDirectory/msi.win-x64.json" --key $env:MUSTER_RELEASE_KEY
if ($LASTEXITCODE -ne 0) { throw 'Feed signing failed' }
# Keep "$OutputDirectory/baseline" (MSI, wixpdb, baseline.json) and the
# extracted stage: later releases build their patches from them.
