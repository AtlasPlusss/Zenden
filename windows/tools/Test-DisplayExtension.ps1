[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Extended,
    [Parameter(Mandatory)][string]$Restored
)

$ErrorActionPreference = 'Stop'

function Read-DisplaySnapshot([string]$Path) {
    $snapshot = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
    $paths = @($snapshot.Paths)
    if ($paths.Count -eq 0 -or @($paths | Where-Object {
        -not $_.SourceId -or -not $_.TargetId -or $null -eq $_.X -or $null -eq $_.Y -or
        $_.Width -le 0 -or $_.Height -le 0
    }).Count -gt 0) {
        throw "Snapshot '$Path' needs active paths with source IDs, target IDs and source bounds."
    }
    return $paths
}

function Get-RouteKey($Path) {
    return "$($Path.SourceId)>$($Path.TargetId)"
}

function Get-PathState($Path) {
    return "$(Get-RouteKey $Path):$($Path.X),$($Path.Y),$($Path.Width),$($Path.Height)"
}

$before = @(Read-DisplaySnapshot $Baseline)
$added = @(Read-DisplaySnapshot $Extended)
$after = @(Read-DisplaySnapshot $Restored)

$initialSources = @($before.SourceId | Sort-Object -Unique)
$initialTargets = @($before.TargetId | Sort-Object -Unique)
$newSources = @($added.SourceId | Sort-Object -Unique | Where-Object { $_ -notin $initialSources })
$newTargets = @($added.TargetId | Sort-Object -Unique | Where-Object { $_ -notin $initialTargets })

if ($newSources.Count -ne 1 -or $newTargets.Count -ne 1) {
    throw 'An extension must add exactly one independent source and one target. A mirrored target is not an extension.'
}
$extendedRoutes = @($added | ForEach-Object { Get-RouteKey $_ })
foreach ($path in $before) {
    if ((Get-RouteKey $path) -notin $extendedRoutes) {
        throw 'Adding the test display removed or reassigned an original route.'
    }
}
if ($added.Count -ne $before.Count + 1) {
    throw 'The extended snapshot must contain exactly one additional route.'
}

$testRoute = $added | Where-Object { $_.SourceId -eq $newSources[0] -and $_.TargetId -eq $newTargets[0] }
if (-not $testRoute) {
    throw 'The new independent source must feed the new target.'
}

# Independent routes should occupy different desktop space. Touching edges are valid.
foreach ($path in @($added | Where-Object { $_.SourceId -in $initialSources })) {
    $overlapX = ([long]$testRoute.X -lt [long]$path.X + [long]$path.Width) -and
        ([long]$path.X -lt [long]$testRoute.X + [long]$testRoute.Width)
    $overlapY = ([long]$testRoute.Y -lt [long]$path.Y + [long]$path.Height) -and
        ([long]$path.Y -lt [long]$testRoute.Y + [long]$testRoute.Height)
    if ($overlapX -and $overlapY) {
        throw 'The new source bounds overlap an original desktop source.'
    }
}

$initialState = @($before | ForEach-Object { Get-PathState $_ })
$restoredState = @($after | ForEach-Object { Get-PathState $_ })
if (Compare-Object -ReferenceObject $initialState -DifferenceObject $restoredState) {
    throw 'Removing the display did not restore the original routes and desktop bounds.'
}

[pscustomobject]@{
    Result = 'PASS'
    OriginalSourceCount = $initialSources.Count
    ExtendedSourceCount = $initialSources.Count + 1
    NewSource = $testRoute.SourceId
    NewTarget = $testRoute.TargetId
    RestoredSourceCount = $initialSources.Count
} | ConvertTo-Json
