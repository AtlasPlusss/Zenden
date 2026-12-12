[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'This baseline requires Windows.'
}

Add-Type -AssemblyName System.Windows.Forms

$os = Get-CimInstance Win32_OperatingSystem
$adapters = @(Get-CimInstance Win32_VideoController | ForEach-Object {
    [pscustomobject]@{ Name = $_.Name; DriverVersion = $_.DriverVersion }
})
$screens = @([Windows.Forms.Screen]::AllScreens | ForEach-Object {
    $bounds = $_.Bounds
    [pscustomobject]@{
        Name = $_.DeviceName
        Primary = $_.Primary
        X = $bounds.X
        Y = $bounds.Y
        Width = $bounds.Width
        Height = $bounds.Height
    }
})

$kits = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10'
$include = Join-Path $kits 'Include'
$library = Join-Path $kits 'Lib'
$sdkVersions = @(if (Test-Path -LiteralPath $include) {
    Get-ChildItem -LiteralPath $include -Directory | Select-Object -ExpandProperty Name
})
$iddHeaders = @(if (Test-Path -LiteralPath $include) {
    Get-ChildItem -LiteralPath $include -Recurse -File -Filter IddCx.h | Select-Object -ExpandProperty FullName
})
$iddLibraries = @(if (Test-Path -LiteralPath $library) {
    Get-ChildItem -LiteralPath $library -Recurse -File -Filter IddCxStub.lib | Select-Object -ExpandProperty FullName
})

[pscustomobject]@{
    Windows = [pscustomobject]@{
        Edition = $os.Caption
        Version = $os.Version
        Architecture = $os.OSArchitecture
    }
    Adapters = $adapters
    DisplayCount = $screens.Count
    Displays = $screens
    KitIncludeVersions = $sdkVersions
    IddCxHeaders = $iddHeaders
    IddCxLibraries = $iddLibraries
} | ConvertTo-Json -Depth 4
