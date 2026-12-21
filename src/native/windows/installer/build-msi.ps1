#requires -Version 7.4
param(
    [version]$Version,
    [ValidateSet('Debug','Release')][string]$Configuration = 'Release',
    [string]$Wix = $env:WIX,
    [string]$RuntimeDirectory,
    [string]$MediaDirectory,
    [switch]$Install,
    [switch]$NoRestore,
    [string]$Account,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$WintunArchive = $env:WINTUN_ARCHIVE
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = (Resolve-Path "$PSScriptRoot\..\..\..\..").Path
if (!$Version) { $Version = [version](python "$root\scripts\desktop-version.py") }
$buildNumber = [int](python "$root\scripts\desktop-version.py" --build-number)
$project = "$root\src\native\windows"
$out = [IO.Directory]::CreateDirectory($OutputDirectory).FullName
if (!$Wix) { $Wix = Split-Path (Get-Command candle.exe -ErrorAction Stop).Source }
if (Test-Path -LiteralPath "$Wix\bin\candle.exe") { $Wix = Join-Path $Wix 'bin' }
$Wix = (Resolve-Path -LiteralPath $Wix).Path
if ($RuntimeDirectory) { $RuntimeDirectory = (Resolve-Path -LiteralPath $RuntimeDirectory).Path }
$profileName = if ($Configuration -eq 'Debug') { 'dev' } else { 'release' }
$dest = Join-Path $out "$Version-$Configuration"
if (Test-Path -LiteralPath $dest) { throw "Output already exists: $dest" }
if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') { throw 'Use the x64 MSVC Rust toolchain' }
$work = [IO.Directory]::CreateTempSubdirectory('muster-msi-').FullName
$stage = [IO.Directory]::CreateDirectory("$work\payload").FullName
$manifest = "$root\src\muster\Cargo.toml"
$previousVersion = $env:MUSTER_WINDOWS_VERSION
$previousViewer = $env:MUSTER_WINDOWS_VIEWER
Push-Location $root
try {
    $env:MUSTER_WINDOWS_VERSION = $Version.ToString()
    if ($MediaDirectory) {
        if ($RuntimeDirectory) { throw 'Choose one source of media binaries' }
        $env:MUSTER_WINDOWS_VIEWER = (Resolve-Path -LiteralPath $MediaDirectory).Path
        foreach ($archive in 'Host-Sources.zip','Viewer-Sources.zip') {
            if (!(Test-Path -LiteralPath "$env:MUSTER_WINDOWS_VIEWER\$archive" -PathType Leaf)) {
                throw "Missing corresponding sources: $archive"
            }
        }
    } elseif (!$RuntimeDirectory) {
        $vcpkg = $env:VCPKG_ROOT
        if (!$vcpkg) {
            $tool = Get-Command vcpkg -ErrorAction SilentlyContinue
            if ($tool) { $vcpkg = Split-Path $tool.Source }
        }
        if (!$vcpkg) { throw 'Set VCPKG_ROOT to the pinned checkout documented in addons/remote-desktop/README.md' }
        $env:MUSTER_WINDOWS_VIEWER = "$work\viewer"
        python -X utf8 "$root\addons\remote-desktop\build-viewer.py" $vcpkg "$work\media-build" $env:MUSTER_WINDOWS_VIEWER
        $msys = if ($env:MSYS2_ROOT) { $env:MSYS2_ROOT } else { 'C:\msys64' }
        python -X utf8 "$root\addons\remote-desktop\build-windows-host.py" "$work\host-build" $env:MUSTER_WINDOWS_VIEWER $msys
    }
    $daemon = @(cargo build --manifest-path $manifest --profile $profileName --locked -p muster-app-core --message-format=json-render-diagnostics -p musterd -p muster-cli -p muster-ffi -p muster-browser -p muster-vnet -p muster-secure-surface |
        ForEach-Object { ConvertFrom-Json $_ } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'musterd' -and $_.executable })
    if ($daemon.Count -ne 1) { throw 'Missing daemon build artifact' }
    $bin = Split-Path $daemon[0].executable
    $cliVersion = & "$bin\muster.exe" --version
    if ($cliVersion -ne "muster $Version") { throw "Unexpected CLI version: $cliVersion" }
    & "$bin\muster.exe" --help | Out-Null
    $restore = @()
    if ($NoRestore) { $restore += '--no-restore' }
    dotnet publish "$project\Muster.csproj" -c $Configuration -r win-x64 "-p:Version=$Version" "-p:MusterBuildNumber=$buildNumber" -o "$work\gui" @restore
    # Only Muster.exe ships, so its Chinese strings must be inside the single-file bundle.
    if (Test-Path -LiteralPath "$work\gui\zh-Hans\Muster.resources.dll") {
        throw 'zh-Hans\Muster.resources.dll was left beside Muster.exe instead of bundled'
    }
    Copy-Item -LiteralPath "$work\gui\Muster.exe" -Destination $stage
    foreach ($file in 'muster-update.exe','muster-tun.exe','musterd.exe','muster-stream-worker.exe','muster-secure-surface.exe','muster-vnet.exe','muster_ffi.dll','muster-browser-host.exe','muster-codex-desktop.exe') {
        Copy-Item -LiteralPath "$bin\$file" -Destination $stage
    }
    $cli = [IO.Directory]::CreateDirectory("$stage\cli")
    Copy-Item -LiteralPath "$bin\muster.exe" -Destination $cli.FullName
    if (!$WintunArchive) {
        $WintunArchive = "$work\wintun.zip"
        Invoke-WebRequest 'https://www.wintun.net/builds/wintun-0.14.1.zip' -OutFile $WintunArchive
    }
    if ((Get-FileHash -LiteralPath $WintunArchive).Hash -ne '07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51') {
        throw 'Wintun archive hash mismatch'
    }
    Expand-Archive -LiteralPath $WintunArchive -DestinationPath "$work\driver"
    Copy-Item -LiteralPath "$work\driver\wintun\bin\amd64\wintun.dll" -Destination $stage
    Copy-Item -LiteralPath "$work\driver\wintun\LICENSE.txt" -Destination "$stage\Wintun-LICENSE.txt"
    Copy-Item -LiteralPath "$root\LICENSE" -Destination "$stage\LICENSE.txt"
    python -X utf8 "$PSScriptRoot\runtime-notices.py" "$project\obj\project.assets.json" "$stage\Runtime-Notices.txt"
    Copy-Item -LiteralPath "$PSScriptRoot\dev.linsheng.muster.browser.json" -Destination $stage
    $extension = [IO.Directory]::CreateDirectory("$stage\AgentHaloBrowser")
    foreach ($file in 'manifest.json','sw.js','jumper.js') {
        Copy-Item -LiteralPath "$root\src\browser\agenthalo-extension\$file" -Destination $extension.FullName
    }
    $argsMsi = @('--stage', $work, '--configuration', $Configuration, '--output', $dest, '--wix', $Wix,
        '--prepare', $Version.ToString(), '--build-number', $buildNumber)
    if ($RuntimeDirectory) { $argsMsi += @('--runtime', $RuntimeDirectory) }
    python -X utf8 "$PSScriptRoot\build-msi.py" @argsMsi
    $msi = Get-ChildItem -LiteralPath $dest -Filter '*.msi' -File
    $hash = Get-FileHash -LiteralPath $msi.FullName
    $hash
    if ($Install) {
        & "$PSScriptRoot\Install-MsiChannel.ps1" -Msi $msi.FullName -Account $Account -LocalBuildSha256 $hash.Hash
    }
} finally {
    Pop-Location
    $env:MUSTER_WINDOWS_VERSION = $previousVersion
    $env:MUSTER_WINDOWS_VIEWER = $previousViewer
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    if ([IO.Path]::GetDirectoryName($work) -eq $tempRoot -and [IO.Path]::GetFileName($work).StartsWith('muster-msi-')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
