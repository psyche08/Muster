#requires -Version 7.4
# Exercise Muster's UIA adapter against an independent application on the interactive desktop.
$ErrorActionPreference = 'Stop'
$edge = Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe'
$fixture = [IO.Directory]::CreateTempSubdirectory('muster-uia-')
$page = Join-Path $fixture.FullName 'fixture.html'
$label = "Muster fixture $([guid]::NewGuid().ToString('N'))"
[IO.File]::WriteAllText($page, "<!doctype html><title>Desktop control fixture</title><button onclick=""this.textContent += ' complete'"">$label</button>")
$profile = Join-Path $fixture.FullName 'profile'
$previousPid = $env:MUSTER_UIA_FIXTURE_PID
$previousButton = $env:MUSTER_UIA_FIXTURE_BUTTON
$process = Start-Process $edge -ArgumentList @("--user-data-dir=`"$profile`"", "--app=`"$(([uri]$page).AbsoluteUri)`"", '--no-first-run', '--disable-background-mode', '--force-renderer-accessibility') -PassThru
try {
    $env:MUSTER_UIA_FIXTURE_PID = $process.Id
    $env:MUSTER_UIA_FIXTURE_BUTTON = $label
    cargo test --locked --manifest-path "$PSScriptRoot/../../muster/Cargo.toml" -p muster-platform operates_an_isolated_windows_application -- --ignored
    if ($LASTEXITCODE) { throw 'UI Automation fixture failed' }
} finally {
    $env:MUSTER_UIA_FIXTURE_PID = $previousPid
    $env:MUSTER_UIA_FIXTURE_BUTTON = $previousButton
    if (!$process.HasExited) { [void]$process.CloseMainWindow(); [void]$process.WaitForExit(5000) }
    if ($process.HasExited -and $fixture.Parent.FullName -eq [IO.Path]::GetTempPath().TrimEnd('\') -and $fixture.Name.StartsWith('muster-uia-')) {
        Remove-Item -LiteralPath $fixture.FullName -Recurse -Force
    }
}
