[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$DeviceSerial,
    [ValidateRange(1, 2)][int]$DisplaySlot = 1,
    [string]$Executable = (Join-Path $PSScriptRoot '../target/release/zenden.exe')
)

$ErrorActionPreference = 'Stop'
$sender = (Resolve-Path -LiteralPath $Executable).Path
$adb = (Get-Command adb.exe -CommandType Application -ErrorAction SilentlyContinue).Source
if (-not $adb) {
    $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
    $adb = Join-Path $sdk 'platform-tools\adb.exe'
    if (-not (Test-Path -LiteralPath $adb -PathType Leaf)) {
        throw 'Install Android SDK Platform-Tools or add adb.exe to PATH.'
    }
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Open PowerShell as Administrator to create the Windows software display device.'
}

$previousCode = $env:ZENDEN_ANDROID_CODE
$code = Read-Host 'Enter the Android USB pairing code' -AsSecureString
$secret = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($code)
try {
    $env:ZENDEN_ANDROID_CODE = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($secret).Trim()
} finally {
    [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($secret)
    $code.Dispose()
}

$port = 0
try {
    if ($env:ZENDEN_ANDROID_CODE -notmatch '^[0-9a-fA-F]{32}$') {
        throw 'Enter all 32 characters shown in the Android app.'
    }
    $forward = & $adb -s $DeviceSerial forward --no-rebind tcp:0 tcp:7801
    $candidate = 0
    if ($LASTEXITCODE -ne 0 -or -not [int]::TryParse(($forward | Select-Object -Last 1), [ref]$candidate) -or
        $candidate -lt 1 -or $candidate -gt 65535) {
        throw 'ADB could not forward the Android USB receiver port.'
    }
    $port = $candidate
    $process = Start-Process -FilePath $sender -ArgumentList @('--android-usb', "$port", "$DisplaySlot") -PassThru
    $env:ZENDEN_ANDROID_CODE = $previousCode
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) {
        throw "Zenden exited with code $($process.ExitCode)."
    }
} finally {
    $env:ZENDEN_ANDROID_CODE = $previousCode
    if ($port -gt 0) {
        & $adb -s $DeviceSerial forward --remove "tcp:$port"
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "ADB could not remove its forward on port $port."
        }
    }
}
