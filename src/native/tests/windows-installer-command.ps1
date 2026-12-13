#requires -Version 5.1
# Run with x64 Windows PowerShell. Parse the installer without starting it.
$ErrorActionPreference = 'Stop'
$file = (Resolve-Path "$PSScriptRoot\..\windows\installer\Apply-Update.ps1").Path
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($file, [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }
$functions = $ast.EndBlock.Statements | Where-Object { $_ -is [Management.Automation.Language.FunctionDefinitionAst] }
$machine = $functions | Where-Object Name -eq 'Install-MachineRelease'
$format = $functions | Where-Object Name -eq 'Get-MachineInstallArguments'
if (!$machine -or !$format) { throw 'Missing installer functions' }
. ([scriptblock]::Create($format.Extent.Text))

$ps = Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\powershell.exe'
# Reparse the entire function and compare its text, including the literal
# quotes, through the same Start-Process argument boundary. Never call it.
$probe = $machine.Extent.Text + @'

$sample = 'quoted "C:\sample\" and "two\\"'
$text = (Get-Item Function:\Install-MachineRelease).ScriptBlock.ToString() + $sample
$hash = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::Unicode.GetBytes($text))
[Console]::WriteLine([BitConverter]::ToString($hash))
'@
$expected = $machine.Body.GetScriptBlock().ToString() + 'quoted "C:\sample\" and "two\\"'
$digest = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::Unicode.GetBytes($expected))
$arguments = Get-MachineInstallArguments $ps $probe
$output = [IO.Path]::GetTempFileName()
try {
    $child = Start-Process -FilePath $ps -ArgumentList $arguments -WindowStyle Hidden -RedirectStandardOutput $output -PassThru -Wait
    if ($child.ExitCode -ne 0 -or [IO.File]::ReadAllText($output).Trim() -cne [BitConverter]::ToString($digest)) {
        throw 'Windows PowerShell did not receive the machine installer intact.'
    }
} finally { Remove-Item -LiteralPath $output }
try {
    Get-MachineInstallArguments $ps ('x' * 32767) | Out-Null
    throw 'Oversized command accepted'
} catch {
    if ($_.Exception.Message -notlike '*exceeds the Windows command line limit*') { throw }
}
Write-Output "Installer round trip passed ($($arguments.Length) characters). Oversized command rejected."
