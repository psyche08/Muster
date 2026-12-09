#requires -Version 5.1
<#
.SYNOPSIS
Install the signed Muster MSI baseline once, as an administrator (ADR 0418).

.DESCRIPTION
Afterwards the enrolled account's Muster updates itself with publisher-signed
patches and no UAC prompt. The MSI registers the MusterNetwork and MusterStream
services at the fixed Program Files\Muster\versions\managed path. This script
adds the one registration Windows Installer has no table for, the console
worker task, and adopts a machine set up from the portable ZIP: it removes the
ZIP's service registrations (which point into a versioned directory) so the
MSI can own them.

Run it again with a newer baseline MSI when patches cannot reach the installed
one. Every baseline has the same product code, so the script first uninstalls
the installed baseline and its patches, then installs the new one. The device
identity and user data stay where they are. The node is offline while the
script runs.

Run it from an elevated x64 Windows PowerShell while Muster is closed in the
enrolled account, then open Muster from the Start menu there. -Account
defaults to the account of the installed MSI, or else to the account the ZIP's
MusterNetwork service runs for.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Msi,
    [string]$Account,
    [string]$Log = (Join-Path ([IO.Path]::GetTempPath()) 'Muster-msi-install.log')
)
$ErrorActionPreference = 'Stop'
$administrator = [Security.Principal.WindowsBuiltInRole]::Administrator
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (!$principal.IsInRole($administrator) -or ![Environment]::Is64BitProcess) {
    throw 'Run this from an elevated x64 Windows PowerShell.'
}
$sidType = [Security.Principal.SecurityIdentifier]
$userSid = '\AS-1-(?:5-21|12-1)-(?:[0-9]+-){3}[0-9]+\z'
$networkKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\MusterNetwork'
$streamKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\MusterStream'
$stateKey = 'HKLM:\SOFTWARE\Muster\Installer'
$managed = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Muster\versions\managed'
# The servicing line's product code (build-msi.py PRODUCT, msi.rs PRODUCT_CODE).
$product = '{85A4C336-C706-4CBC-A475-2E29F27B938B}'
$installedSid = if (Test-Path -LiteralPath $stateKey) { (Get-ItemProperty -LiteralPath $stateKey).NodeSid }

if ($Account) {
    $nodeSid = if ($Account -match $userSid) { $Account }
               else { ([Security.Principal.NTAccount]::new($Account)).Translate($sidType).Value }
} elseif ($installedSid) {
    $nodeSid = $installedSid
} elseif ((Test-Path -LiteralPath $networkKey) -and
          (Get-ItemProperty -LiteralPath $networkKey).ImagePath -match ' --service (S-1-(?:5-21|12-1)-(?:[0-9]+-){3}[0-9]+)$') {
    $nodeSid = $Matches[1]
} else {
    throw 'Name the enrolled Windows account with -Account.'
}
if ($nodeSid -notmatch $userSid) { throw "Not a Windows user account: $nodeSid" }
if ($installedSid -and $installedSid -ne $nodeSid) {
    throw "The installed Muster MSI belongs to $installedSid. Uninstall it before enrolling another account."
}

# Windows Installer authorizes later patches against the certificate this
# package registers; never install an unsigned or altered baseline.
$signature = Get-AuthenticodeSignature -LiteralPath $Msi
if ($signature.Status -ne 'Valid') { throw "The MSI signature is not valid: $($signature.StatusMessage)" }

# ZIP registrations point into a versioned directory; the MSI registers its own.
foreach ($key in $streamKey, $networkKey) {
    if (!(Test-Path -LiteralPath $key)) { continue }
    $name = Split-Path $key -Leaf
    $image = (Get-ItemProperty -LiteralPath $key).ImagePath
    # Windows Installer may or may not quote the path it registers.
    if ($image.TrimStart('"') -like ($managed + '\*')) { continue }
    if ($image -notmatch ' --service ' + [regex]::Escape($nodeSid) + '$') {
        throw "$name belongs to another account or installation: $image"
    }
    Stop-Service -Name $name -ErrorAction SilentlyContinue
    & (Join-Path ([Environment]::SystemDirectory) 'sc.exe') delete $name | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Could not remove the portable $name registration ($LASTEXITCODE)" }
    Write-Output "Removed the portable $name registration ($image)"
}

$msiexec = Join-Path ([Environment]::SystemDirectory) 'msiexec.exe'
# Every baseline MSI has the same product code, so Windows Installer refuses
# another one over an installed baseline (1638), and a minor upgrade could not
# remove a file. Uninstall the installed baseline and its patches first; 1605
# means none is installed. The console worker task stays and is updated below.
$removeLog = [IO.Path]::ChangeExtension($Log, '.uninstall.log')
$arguments = '/x ' + $product + ' /qn /norestart /l*v "' + $removeLog + '"'
$code = (Start-Process -FilePath $msiexec -ArgumentList $arguments -Wait -PassThru).ExitCode
if ($code -notin 0, 1605, 3010) {
    throw "Windows Installer could not uninstall the installed Muster MSI ($code). See $removeLog. That installation is still in place."
}
$arguments = '/i "' + [IO.Path]::GetFullPath($Msi) + '" /qn /norestart MUSTERNODESID=' + $nodeSid + ' /l*v "' + $Log + '"'
$code = (Start-Process -FilePath $msiexec -ArgumentList $arguments -Wait -PassThru).ExitCode
if ($code -notin 0, 3010) {
    throw "Windows Installer failed ($code). See $Log. To restore the services, run this script with a working baseline MSI, or reinstall the portable release with Apply-Update.cmd -MachineArchive."
}
# The stream service needs its own SID in its token: the worker task below
# grants its run right to that SID. The MSI does not set the SID type (WiX
# warns its service configuration may not work; ADR 0418). A patch keeps it.
& (Join-Path ([Environment]::SystemDirectory) 'sc.exe') sidtype MusterStream unrestricted | Out-Null
if ($LASTEXITCODE -ne 0) { throw "Could not give MusterStream its service SID ($LASTEXITCODE)" }

# The console worker: the same definition Apply-Update.ps1 registers, at the
# fixed path. Only the stream service's SID may start it outside this script.
$worker = Join-Path $managed 'muster-stream-worker.exe'
if (!(Test-Path -LiteralPath $worker)) { throw "Missing $worker" }
$scheduler = New-Object -ComObject Schedule.Service
$scheduler.Connect()
$folder = $scheduler.GetFolder('\')
$definition = $scheduler.NewTask(0)
$definition.RegistrationInfo.Description = 'Muster physical console stream worker'
$definition.Principal.UserId = $nodeSid
$definition.Principal.LogonType = 3 # TASK_LOGON_INTERACTIVE_TOKEN
$definition.Principal.RunLevel = 0
$definition.Settings.ExecutionTimeLimit = 'PT0S'
$definition.Settings.DisallowStartIfOnBatteries = $false
$definition.Settings.StopIfGoingOnBatteries = $false
$definition.Settings.MultipleInstances = 2 # TASK_INSTANCES_IGNORE_NEW
$logon = $definition.Triggers.Create(9)
$logon.UserId = $nodeSid
foreach ($sessionChange in 1, 8) { # console connect, workstation unlock
    $trigger = $definition.Triggers.Create(11)
    $trigger.StateChange = $sessionChange
    $trigger.UserId = $nodeSid
}
$action = $definition.Actions.Create(0)
$action.Path = $worker
$action.Arguments = '--console-worker'
$action.WorkingDirectory = $managed
$serviceSid = ([Security.Principal.NTAccount]::new('NT SERVICE\MusterStream')).Translate($sidType).Value
$acl = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;$serviceSid)"
[void]$folder.RegisterTaskDefinition('Muster Stream Worker', $definition, 22, $nodeSid, $null, 3, $acl)
# Windows Installer started the service before it had its SID and the task.
Restart-Service -Name MusterStream -ErrorAction Stop

$version = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Muster\Installer').Baseline
Write-Output "Installed the Muster $version MSI baseline for $nodeSid. Later releases update from the account without UAC."
Write-Output 'Remove a portable shortcut or per-user Chrome host registration left by Apply-Update.cmd from that account; the MSI provides machine-wide ones.'
