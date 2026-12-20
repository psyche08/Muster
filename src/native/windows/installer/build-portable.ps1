#requires -Version 7.4
# Compatibility for the former Windows build command. Both profiles now emit an MSI.
& "$PSScriptRoot\build-msi.ps1" @args
