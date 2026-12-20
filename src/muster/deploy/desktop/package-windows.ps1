#requires -Version 7.4
# Compatibility entry point. The Windows release artifact is the x64 WiX MSI.
& "$PSScriptRoot/package-windows-msi.ps1" @args
