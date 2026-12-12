[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Display topology requires Windows.'
}

if (-not ('ZendenDisplayTopology' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class ZendenDisplayTopology {
    private const uint OnlyActivePaths = 2;
    private const uint SourceModeType = 1;
    private const int InsufficientBuffer = 122;

    [StructLayout(LayoutKind.Sequential)]
    private struct Luid {
        public uint Low;
        public int High;
        public string Key(uint id) { return String.Format("{0:X8}:{1:X8}/{2}", High, Low, id); }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Source {
        public Luid Adapter;
        public uint Id, ModeIndex, Status;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Target {
        public Luid Adapter;
        public uint Id, ModeIndex;
        public int Technology;
        public uint Rotation, Scaling, RefreshNumerator, RefreshDenominator, ScanLineOrdering;
        public int Available;
        public uint Status;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Path {
        public Source Source;
        public Target Target;
        public uint Flags;
    }

    // DISPLAYCONFIG_MODE_INFO has a 16-byte header and a 48-byte union.
    // With QDC_ONLY_ACTIVE_PATHS its source-mode fields start at byte 16.
    [StructLayout(LayoutKind.Explicit, Size = 64)]
    private struct Mode {
        [FieldOffset(0)] public uint Type;
        [FieldOffset(16)] public uint Width;
        [FieldOffset(20)] public uint Height;
        [FieldOffset(28)] public int X;
        [FieldOffset(32)] public int Y;
    }

    public sealed class ActivePath {
        public string SourceId { get; set; }
        public string TargetId { get; set; }
        public int OutputTechnology { get; set; }
        public bool IsIndirectVirtual { get; set; }
        public int? X { get; set; }
        public int? Y { get; set; }
        public uint? Width { get; set; }
        public uint? Height { get; set; }
    }

    [DllImport("user32.dll")]
    private static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);

    [DllImport("user32.dll")]
    private static extern int QueryDisplayConfig(uint flags, ref uint pathCount, [Out] Path[] paths,
        ref uint modeCount, [Out] Mode[] modes, IntPtr topology);

    public static ActivePath[] Read() {
        // Hotplug can change the required buffer sizes between the two API calls.
        for (int attempt = 0; attempt < 5; attempt++) {
            uint pathCount, modeCount;
            int status = GetDisplayConfigBufferSizes(OnlyActivePaths, out pathCount, out modeCount);
            if (status != 0) throw new Win32Exception(status, "GetDisplayConfigBufferSizes failed");
            var paths = new Path[pathCount];
            var modes = new Mode[modeCount];
            status = QueryDisplayConfig(OnlyActivePaths, ref pathCount, paths, ref modeCount, modes, IntPtr.Zero);
            if (status == InsufficientBuffer) continue;
            if (status != 0) throw new Win32Exception(status, "QueryDisplayConfig failed");

            var result = new ActivePath[pathCount];
            for (int index = 0; index < result.Length; index++) {
                var path = paths[index];
                var entry = new ActivePath {
                    SourceId = path.Source.Adapter.Key(path.Source.Id),
                    TargetId = path.Target.Adapter.Key(path.Target.Id),
                    OutputTechnology = path.Target.Technology,
                    IsIndirectVirtual = path.Target.Technology == 17
                };
                if (path.Source.ModeIndex < modeCount && modes[path.Source.ModeIndex].Type == SourceModeType) {
                    Mode mode = modes[path.Source.ModeIndex];
                    entry.Width = mode.Width;
                    entry.Height = mode.Height;
                    entry.X = mode.X;
                    entry.Y = mode.Y;
                }
                result[index] = entry;
            }
            return result;
        }
        throw new InvalidOperationException("Display topology changed during every query. Retry after it stabilizes.");
    }
}
'@
}

$paths = @([ZendenDisplayTopology]::Read())
$uniqueSources = @($paths | Select-Object -ExpandProperty SourceId -Unique)
$virtualPaths = @($paths | Where-Object IsIndirectVirtual)
[pscustomobject]@{
    ActivePathCount = $paths.Count
    IndependentSourceCount = $uniqueSources.Count
    IndirectVirtualPathCount = $virtualPaths.Count
    Paths = $paths
} | ConvertTo-Json -Depth 4
