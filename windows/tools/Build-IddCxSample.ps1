[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SampleRoot,
    [string]$TargetsOverlay,
    [string]$DesktopSpectreLibraries,
    [string]$OneCoreSpectreLibraries
)

$ErrorActionPreference = 'Stop'

$sample = (Resolve-Path -LiteralPath $SampleRoot).Path
$driver = Join-Path $sample 'video\IndirectDisplay\IddSampleDriver\IddSampleDriver.vcxproj'
if (-not (Test-Path -LiteralPath $driver -PathType Leaf)) {
    throw 'Use the root of the official Windows driver samples checkout.'
}

$vswhere = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    throw 'Visual Studio Installer and the C++ build tools are required.'
}
$msbuild = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
    -find 'MSBuild\Current\Bin\amd64\MSBuild.exe' | Select-Object -First 1
if ($LASTEXITCODE -ne 0 -or -not $msbuild) {
    throw 'MSBuild with the x64 C++ build tools was not found.'
}

$options = @('/nologo', '/v:minimal', '/t:Build', '/p:Configuration=Release',
    '/p:Platform=x64', '/p:SignMode=Off')
if ($TargetsOverlay) {
    $targets = (Resolve-Path -LiteralPath $TargetsOverlay).Path
    $toolset = Join-Path $targets 'Platforms\x64\PlatformToolsets\WindowsUserModeDriver10.0\Toolset.props'
    if (-not (Test-Path -LiteralPath $toolset -PathType Leaf)) {
        throw 'The temporary targets overlay is missing the x64 WDK toolset.'
    }
    $options += "/p:VCTargetsPath=$targets/"
}
foreach ($platform in @{ Desktop = $DesktopSpectreLibraries; OneCore = $OneCoreSpectreLibraries }.GetEnumerator()) {
    $override = $platform.Value
    if (-not $override) {
        continue
    }
    $libraries = (Resolve-Path -LiteralPath $override).Path
    $name = $platform.Key
    if (-not (Test-Path -LiteralPath (Join-Path $libraries 'libcmt.lib') -PathType Leaf)) {
        throw "Point ${name}SpectreLibraries at the verified x64 $name Spectre library directory."
    }
    $options += "/p:VC_LibraryPath_VC_${name}_CurrentPlatform_spectre=$libraries"
    $options += "/p:VC_LibraryPath_VC_x64_${name}_spectre=$libraries"
}

& $msbuild $driver @options
if ($LASTEXITCODE -ne 0) {
    throw "The IddCx compile-only build failed with MSBuild exit code $LASTEXITCODE."
}
