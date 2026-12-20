#requires -Version 5.1
# Administrator bootstrap or explicit local build. Production upgrades are
# performed by the MSI-installed MusterUpdate service (ADR 0021).
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Msi,
    [string]$Account,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$LocalBuildSha256,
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

$trustedOwners = @('S-1-5-18', 'S-1-5-32-544',
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
$writeMask = [Security.AccessControl.FileSystemRights]'Write, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership'
function Assert-Protected($item) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected reparse point: $($item.FullName)" }
    $acl = Get-Acl -LiteralPath $item.FullName
    $descriptor = [Security.AccessControl.RawSecurityDescriptor]::new($acl.GetSecurityDescriptorBinaryForm(), 0)
    if ($null -eq $descriptor.DiscretionaryAcl) { throw "Unrestricted release path: $($item.FullName)" }
    if ($acl.GetOwner($sidType).Value -notin $trustedOwners) { throw "Unexpected owner: $($item.FullName)" }
    foreach ($rule in $acl.GetAccessRules($true, $true, $sidType)) {
        # CREATOR OWNER may grant rights to the administrator creating a child.
        if ($rule.IdentityReference.Value -eq 'S-1-3-0' -and
            ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly)) { continue }
        # Include GENERIC_ALL and GENERIC_WRITE in inheritable ACEs.
        if ($rule.AccessControlType -eq 'Allow' -and
            (([long]$rule.FileSystemRights -band ([long]$writeMask -bor 0x50000000)) -ne 0) -and
            $rule.IdentityReference.Value -notin $trustedOwners) {
            throw "Unprotected release path: $($item.FullName)"
        }
    }
}
# Verify existing parents top-down before allowing LocalSystem binaries
# to inherit their ACL. An existing managed installation must be protected
# throughout, including any cached worker from a previous update.
$versionsRoot = Split-Path $managed
foreach ($path in (Split-Path $versionsRoot), $versionsRoot, $managed) {
    if (Test-Path -LiteralPath $path) { Assert-Protected (Get-Item -LiteralPath $path -Force) }
}
if (Test-Path -LiteralPath $managed) {
    Get-ChildItem -LiteralPath $managed -Force -Recurse | ForEach-Object { Assert-Protected $_ }
}

# Hold the verified source open without delete/write sharing until MSI has
# consumed it. A local digest is only an explicit administrator choice here.
$Msi = (Resolve-Path -LiteralPath $Msi).Path
if ([IO.Path]::GetExtension($Msi) -ine '.msi') { throw 'Expected one MSI file.' }
$guard = [IO.File]::Open($Msi, 'Open', 'Read', 'Read')
try {
    if ($LocalBuildSha256) {
        if ((Get-FileHash -LiteralPath $Msi).Hash -ine $LocalBuildSha256) { throw 'Local build digest mismatch.' }
    } else {
        $signature = Get-AuthenticodeSignature -LiteralPath $Msi
        if ($signature.Status -ne 'Valid') { throw "The MSI signature is not valid: $($signature.StatusMessage)" }
        $bootstrap = Get-AuthenticodeSignature -LiteralPath $PSCommandPath
        if ($bootstrap.Status -ne 'NotSigned' -and
            ($bootstrap.Status -ne 'Valid' -or $bootstrap.SignerCertificate.Thumbprint -ne $signature.SignerCertificate.Thumbprint)) {
            throw 'Expected a matching signed bootstrap and MSI.'
        }
    }
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = $installer.OpenDatabase($Msi, 0)
    $view = $database.OpenView('SELECT `Value` FROM `Property` WHERE `Property`=''UpgradeCode''')
    $view.Execute()
    if ($view.Fetch().StringData(1) -ine '{4A7EEB7D-76C7-4F19-9E56-0304154596A2}') {
        throw 'This MSI does not belong to the Muster upgrade family.'
    }
    $view.Close()
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($database)
    # Validate all legacy registrations before modifying either. MSI handles
    # managed-to-managed upgrades in one transaction, with no preliminary /x.
    $updateKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\MusterUpdate'
    if (Test-Path -LiteralPath $updateKey) {
        $update = Get-ItemProperty -LiteralPath $updateKey
        if (!$installedSid -or $update.ObjectName -ne 'LocalSystem' -or
            $update.ImagePath.Trim('"') -ine (Join-Path $managed 'muster-update.exe')) {
            throw 'MusterUpdate belongs to another installation.'
        }
    }
    foreach ($key in $streamKey, $networkKey) {
        if (!(Test-Path -LiteralPath $key)) { continue }
        $name = Split-Path $key -Leaf
        $existing = Get-ItemProperty -LiteralPath $key
        $file = if ($key -eq $networkKey) { 'muster-tun.exe' } else { 'muster-stream-host.exe' }
        $versions = [regex]::Escape((Split-Path $managed))
        $pattern = '^"?' + $versions + '\\(managed|[0-9]+\.[0-9]+\.[0-9]+)\\' + [regex]::Escape($file) + '"? --service ' + [regex]::Escape($nodeSid) + '$'
        if ($existing.ObjectName -ne 'LocalSystem' -or $existing.ImagePath -notmatch $pattern) { throw "$name belongs to another account or installation." }
    }
    $msiexec = Join-Path ([Environment]::SystemDirectory) 'msiexec.exe'
    $arguments = '/i "' + $Msi + '" /qn /norestart MUSTERNODESID=' + $nodeSid + ' /l*v "' + [IO.Path]::GetFullPath($Log) + '"'
    $code = (Start-Process -FilePath $msiexec -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru).ExitCode
    if ($code -notin 0, 3010) { throw "Windows Installer failed ($code). See $Log." }
} finally {
    $guard.Dispose()
}
if ($code -eq 3010) { Write-Warning 'Windows Installer requested a reboot.' }
if (!(Get-Service -Name MusterUpdate -ErrorAction Stop)) { throw 'MusterUpdate is missing.' }

# The console worker stays at the managed path across upgrades.
# Grant the stream service SID permission to start the task.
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
# Start again with the newly registered console task.
Restart-Service -Name MusterStream -ErrorAction Stop

$version = (Get-Item -LiteralPath "$managed\Muster.exe").VersionInfo.ProductVersion
Write-Output "Installed the Muster $version MSI for $nodeSid. Signed updates use MusterUpdate."
Write-Output "Open $managed\Muster.exe as the enrolled user to complete migration."
