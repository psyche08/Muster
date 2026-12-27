#requires -Version 7.4
# The key and the signature of the Windows test channel (ADR 0021). The key is
# made in this PC's TPM and cannot leave it, and Windows asks for its PIN at
# every signature. It is not the release key and cannot stand in for it.
#
#   test-feed.ps1 -CreateKey                       once; writes test-public.pem
#   test-feed.ps1 -Directory DIR -Version 1.2.345  writes and signs the feed,
#                                                  and adds to test-versions.txt
param(
    [Parameter(Mandatory, ParameterSetName = 'Create')][switch]$CreateKey,
    [Parameter(Mandatory, ParameterSetName = 'Sign')][string]$Directory,
    [Parameter(Mandatory, ParameterSetName = 'Sign')][string]$Version
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$feedName = 'msi.win-x64.test.json'
$keyName = 'Muster test updates'
$provider = [Security.Cryptography.CngProvider]::MicrosoftPlatformCryptoProvider
$record = "$PSScriptRoot/test-versions.txt"
$publicFile = [IO.Path]::GetFullPath("$PSScriptRoot/../../crates/muster-app-core/src/desktop_update/test-public.pem")
$compiled = [IO.File]::ReadAllText($publicFile).ReplaceLineEndings("`n").Trim()

Add-Type -Namespace Muster -Name NCrypt -MemberDefinition @'
[DllImport("ncrypt.dll")]
public static extern int NCryptSignHash(Microsoft.Win32.SafeHandles.SafeNCryptKeyHandle key, IntPtr padding,
    byte[] hash, int hashLength, byte[] signature, int capacity, out int written, int flags);
'@

# The key must refuse to sign where Windows cannot ask for its PIN: without one,
# any program of this account could sign. Some TPM providers accept a UI policy
# and ignore it (as Presence.cs checks for the presence key).
function Assert-Protected {
    $key = [Security.Cryptography.CngKey]::Open($keyName, $provider, 'Silent')
    $asks = [Security.Cryptography.CngUIProtectionLevels]::ForceHighProtection
    if ("$($key.AlgorithmGroup)" -ne 'ECDSA' -or $key.KeySize -ne 256 -or $key.KeyUsage -ne 'Signing' -or
        $key.ExportPolicy -ne 'None' -or ($key.UIPolicy.ProtectionLevel -band $asks) -ne $asks) {
        throw "The TPM key '$keyName' is not a protected P-256 signing key. Do not use it."
    }
    $written = 0
    $silent = 0x40
    $status = [Muster.NCrypt]::NCryptSignHash($key.Handle, [IntPtr]::Zero, [byte[]]::new(32), 32, [byte[]]::new(64), 64, [ref]$written, $silent)
    # NTE_SILENT_CONTEXT or NTE_UI_REQUIRED
    if ($status -notin 0x80090022, 0x8009002e) {
        throw ("The TPM key '$keyName' does not insist on its PIN (0x{0:X8}). Do not use it." -f $status)
    }
}

function Open-TestKey {
    Assert-Protected
    [Security.Cryptography.ECDsaCng]::new([Security.Cryptography.CngKey]::Open($keyName, $provider))
}

function Get-PublicPem($Signer) { $Signer.ExportSubjectPublicKeyInfoPem().ReplaceLineEndings("`n").Trim() }

if ($CreateKey) {
    $exists = [Security.Cryptography.CngKey]::Exists($keyName, $provider)
    if ($compiled) {
        if ($exists -and (Get-PublicPem (Open-TestKey)) -ceq $compiled) { Write-Output 'The test key is ready already.'; return }
        throw "$publicFile names another key. Every PC that takes test versions trusts that one."
    }
    # Never adopt a key that this script did not just make: whoever made it may
    # know its PIN, or another branch may already name it.
    if ($exists) {
        throw "This PC already has a TPM key '$keyName' that this tree does not name. If another branch names it, use that branch. " +
            "If nothing does, delete it and run this again: [Security.Cryptography.CngKey]::Open('$keyName', " +
            "[Security.Cryptography.CngProvider]::MicrosoftPlatformCryptoProvider).Delete()"
    }
    $options = [Security.Cryptography.CngKeyCreationParameters]::new()
    $options.Provider = $provider
    $options.ExportPolicy = 'None'
    $options.KeyUsage = 'Signing'
    $options.UIPolicy = [Security.Cryptography.CngUIPolicy]::new('ForceHighProtection', $keyName,
        'Signs Muster test versions for Windows PCs that allow them.', $null, 'Choose a PIN for signing Muster test versions')
    $created = [Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::ECDsaP256, $keyName, $options)
    try {
        $public = Get-PublicPem (Open-TestKey)
        [IO.File]::WriteAllText($publicFile, "$public`n")
    }
    catch { $created.Delete(); throw }
    Write-Output "The test key is ready. Commit its public half: $publicFile"
    return
}

if (-not $compiled) { throw 'Create the test key first: test-feed.ps1 -CreateKey' }
$signer = Open-TestKey
if ((Get-PublicPem $signer) -cne $compiled) { throw 'This is not the test key that Muster has compiled in' }
$Directory = (Resolve-Path -LiteralPath $Directory).ProviderPath
$feed = Join-Path $Directory $feedName
Remove-Item -LiteralPath $feed, "$feed.sig" -ErrorAction Ignore
# The same checks as for a release: the exact MSI, its length and its digest.
python -X utf8 "$PSScriptRoot/msi-feed.py" $Directory --version $Version --test
$data = [IO.File]::ReadAllBytes($feed)
$package = [Text.Encoding]::UTF8.GetString($data) | ConvertFrom-Json
Write-Output "Signing $($package.file), SHA-256 $($package.sha256). Windows asks for the PIN."
$payload = [byte[]]([Text.Encoding]::UTF8.GetBytes("$feedName`n") + $data)
$sha256 = [Security.Cryptography.HashAlgorithmName]::SHA256
$der = [Security.Cryptography.DSASignatureFormat]::Rfc3279DerSequence
$signature = $signer.SignData($payload, $sha256, $der)
$check = [Security.Cryptography.ECDsa]::Create()
$check.ImportFromPem($compiled)
if (-not $check.VerifyData($payload, $signature, $sha256, $der)) { throw 'The signature does not verify' }
[IO.File]::WriteAllBytes("$feed.sig", $signature)
$line = "$($package.version) $($package.sha256)"
if ([IO.File]::ReadAllLines($record) -cnotcontains $line) { [IO.File]::AppendAllText($record, "$line`n") }
Write-Output "Signed $feedName and added $Version to test-versions.txt, to be committed. Publish the MSI and its sources first, then $feedName.sig, then $feedName."
