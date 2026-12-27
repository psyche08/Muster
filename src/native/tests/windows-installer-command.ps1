#requires -Version 5.1
# Read compiled MSI tables without installing anything or starting services.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][ValidateSet('Debug','Release')][string]$Configuration,
      [int]$BuildNumber, [version]$ProductVersion)
$ErrorActionPreference = 'Stop'
$file = (Resolve-Path "$PSScriptRoot\..\windows\installer\Install-MsiChannel.ps1").Path
$errors = $null
[void][Management.Automation.Language.Parser]::ParseFile($file, [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }

$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $installer.OpenDatabase((Resolve-Path -LiteralPath $Msi).Path, 0)
function Read-MsiValue([string]$table, [string]$column, [string]$key, [string]$id) {
    $query = 'SELECT `{0}` FROM `{1}` WHERE `{2}`=''{3}''' -f $column,$table,$key,$id
    $view = $db.OpenView($query)
    [void]$view.Execute()
    try {
        $row = $view.Fetch()
        if (!$row -or $view.Fetch()) { throw "Expected exactly one $id in $table" }
        $row.StringData(1)
    } finally { [void]$view.Close() }
}
function Assert-MsiValue($table, $column, $key, $id, $expected) {
    $actual = Read-MsiValue $table $column $key $id
    if ([string]$actual -cne [string]$expected) { throw "Unexpected $table.$column for $id ($actual)" }
}
Assert-MsiValue Property Value Property UpgradeCode '{4A7EEB7D-76C7-4F19-9E56-0304154596A2}'
Assert-MsiValue Registry Value Name Configuration $Configuration
Assert-MsiValue Registry Value Name NodeSid '[MUSTERNODESID]'
Assert-MsiValue ServiceInstall Name ServiceInstall SUpdate MusterUpdate
Assert-MsiValue ServiceInstall StartType ServiceInstall SUpdate 3
Assert-MsiValue ServiceInstall StartName ServiceInstall SUpdate ''
Assert-MsiValue ServiceControl Event Name MusterUpdate 162
Assert-MsiValue MsiLockPermissionsEx SDDLText LockObject SUpdate 'D:P(A;;GA;;;SY)(A;;GA;;;BA)'
Assert-MsiValue MsiLockPermissionsEx SDDLText LockObject UpdateCache 'D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)'
Assert-MsiValue MsiLockPermissionsEx SDDLText LockObject SNetwork 'D:P(A;;GA;;;SY)(A;;GA;;;BA)'
foreach ($action in 'SetNetworkAcl','SetUpdateAcl','SetCacheAcl') {
    Assert-MsiValue CustomAction Type Action $action 3106
    Assert-MsiValue CustomAction Source Action $action System64Folder
}
# Removing Muster turns test versions off; an upgrade keeps the choice (ADR
# 0021). 3682: at the commit, as SYSTEM, a failure is ignored.
Assert-MsiValue CustomAction Type Action ForgetTestUpdates 3682
Assert-MsiValue CustomAction Target Action ForgetTestUpdates '"[System64Folder]reg.exe" delete "HKLM\SOFTWARE\Muster\TestUpdates" /f /reg:64'
Assert-MsiValue InstallExecuteSequence Condition Action ForgetTestUpdates 'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'
$previous = 0
foreach ($action in 'FindRelatedProducts','AppSearch','LaunchConditions','InstallInitialize','RemoveExistingProducts','StopServices','InstallServices','SetStreamSid','SetNetworkAcl','SetUpdateAcl','SetCacheAcl','StartServices','InstallFinalize') {
    $sequence = [int](Read-MsiValue InstallExecuteSequence Sequence Action $action)
    if ($sequence -le $previous) { throw "Installer sequence out of order at $action" }
    $previous = $sequence
}
$version = Read-MsiValue Property Value Property ProductVersion
if ($PSBoundParameters.ContainsKey('BuildNumber')) {
    if (!$ProductVersion) {
        $ProductVersion = [version]([xml](Get-Content -Raw "$PSScriptRoot/../windows/Muster.csproj")).Project.PropertyGroup.Version
    }
    $expectedMsi = "$($ProductVersion.Major).$($ProductVersion.Minor).$BuildNumber"
    if ($version -ne $expectedMsi) { throw "Expected MSI $expectedMsi, got $version" }
    # The WiX File key is F plus the first 32 hex digits of SHA256("muster.exe").
    Assert-MsiValue File Version File F7522e28978679ead9c581ff42ae27fff "$expectedMsi.0"
}
Assert-MsiValue Upgrade VersionMax ActionProperty WIX_UPGRADE_DETECTED $version
Assert-MsiValue Upgrade VersionMin ActionProperty WIX_DOWNGRADE_DETECTED $version
Assert-MsiValue Upgrade Attributes ActionProperty MUSTERSAMEVERSION 770
Write-Output "$Configuration $version MSI table checks passed."
