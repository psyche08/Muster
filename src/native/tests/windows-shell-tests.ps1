# Builds the Windows shell's tests and runs them side by side; exits 1 when one fails.
# They open real windows for some seconds, so they need a desktop session. They start
# neither Muster.exe nor a daemon.
param(
    [string[]]$Suite = @("windows-agent-catalog", "windows-composer", "windows-terminal", "windows-window", "windows-worktree"),
    [int]$Seconds = 180
)
$ErrorActionPreference = "Stop"

# One after another: they share the shell's own build.
$runs = foreach ($name in $Suite) {
    $project = (Get-ChildItem (Join-Path $PSScriptRoot $name) -Filter *.csproj).FullName
    dotnet build $project -c Release --nologo -v quiet | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$name does not build" }
    $program = dotnet msbuild $project -p:Configuration=Release -getProperty:RunCommand
    $log = [System.IO.Path]::GetTempFileName()
    @{ Name = $name; Log = $log; Program = $program }
}
foreach ($run in $runs) {
    $run.Process = Start-Process $run.Program -PassThru -NoNewWindow -RedirectStandardOutput $run.Log -RedirectStandardError "$($run.Log).err"
    $null = $run.Process.Handle # keeps the exit code readable
}
$end = (Get-Date).AddSeconds($Seconds)
$failed = 0
foreach ($run in $runs) {
    $left = [Math]::Max(0, [int]($end - (Get-Date)).TotalMilliseconds)
    $result = if ($run.Process.WaitForExit($left)) { "exit $($run.Process.ExitCode)" } else { $run.Process.Kill($true); "no answer after $Seconds s" }
    Write-Host "$($run.Name): $result"
    if ($result -ne "exit 0") {
        $failed++
        Get-Content $run.Log, "$($run.Log).err" | Select-Object -Last 40 | Out-Host
    }
    Remove-Item $run.Log, "$($run.Log).err" -ErrorAction SilentlyContinue
}
exit [int]($failed -gt 0)
