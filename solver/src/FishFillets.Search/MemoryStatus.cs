using System.Runtime.InteropServices;

namespace FishFillets.Search;

/// <summary>
/// One reading of the machine's and this process's memory, for
/// <see cref="MemoryGuard"/> (solver/docs/041). All figures in bytes.
/// </summary>
/// <param name="AvailablePhysical">
/// Physical memory available now. On Windows this is free + zeroed + <b>standby</b>
/// pages: the file cache and SysMain's prefetch count as available, because the
/// memory manager hands them out on demand without writing anything to disk.
/// </param>
/// <param name="TotalPhysical">Physical memory installed (or the container limit).</param>
/// <param name="AvailableCommit">
/// Commit limit minus commit charge (Windows' "available page file"). When it runs
/// out an allocation fails with <see cref="OutOfMemoryException"/> even with RAM free.
/// </param>
/// <param name="PrivateBytes">Everything this process has committed: GC heaps, large arrays, caches.</param>
/// <param name="WorkingSet">
/// The part of this process resident in RAM. Private bytes well above it mean
/// Windows has started trimming the process - compressing or paging its pages out.
/// Zero where it cannot be read (then that signal is not used).
/// </param>
public readonly record struct MemorySample(
    long AvailablePhysical,
    long TotalPhysical,
    long AvailableCommit,
    long PrivateBytes,
    long WorkingSet);

/// <summary>
/// The machine's physical memory and this process's use of it. On Windows it asks
/// <c>GlobalMemoryStatusEx</c> and <c>K32GetProcessMemoryInfo</c>, which report
/// what is free right now; on Linux it reads <c>/proc</c> and the cgroup limits
/// (<see cref="LinuxMemory"/>). Elsewhere, or if that fails, it falls back to
/// what the GC sees: the total or a container limit, not what other processes
/// leave free, and no working-set figure.
/// </summary>
public static partial class MemoryStatus
{
    [StructLayout(LayoutKind.Sequential)]
    private struct MemoryStatusEx
    {
        public uint Length;
        public uint MemoryLoad;
        public ulong TotalPhys;
        public ulong AvailPhys;
        public ulong TotalPageFile;
        public ulong AvailPageFile;
        public ulong TotalVirtual;
        public ulong AvailVirtual;
        public ulong AvailExtendedVirtual;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessMemoryCountersEx
    {
        public uint Cb;
        public uint PageFaultCount;
        public nuint PeakWorkingSetSize;
        public nuint WorkingSetSize;
        public nuint QuotaPeakPagedPoolUsage;
        public nuint QuotaPagedPoolUsage;
        public nuint QuotaPeakNonPagedPoolUsage;
        public nuint QuotaNonPagedPoolUsage;
        public nuint PagefileUsage;
        public nuint PeakPagefileUsage;
        public nuint PrivateUsage;
    }

    /// <summary>Physical memory free now, in bytes.</summary>
    public static long AvailablePhysicalBytes() =>
        TryQuery(out MemoryStatusEx status) ? (long)status.AvailPhys
        : LinuxMemory.TryRead(out MemorySample linux) ? linux.AvailablePhysical
        : GC.GetGCMemoryInfo().TotalAvailableMemoryBytes;

    /// <summary>Physical memory installed, in bytes.</summary>
    public static long TotalPhysicalBytes() =>
        TryQuery(out MemoryStatusEx status) ? (long)status.TotalPhys
        : LinuxMemory.TryRead(out MemorySample linux) ? linux.TotalPhysical
        : GC.GetGCMemoryInfo().TotalAvailableMemoryBytes;

    /// <summary>
    /// A full reading; tens of microseconds on Windows, a few small /proc files on
    /// Linux (<see cref="LinuxMemory"/>), so callers cache it.
    /// </summary>
    public static MemorySample Sample()
    {
        if (TryQuery(out MemoryStatusEx status))
        {
            long privateBytes;
            long workingSet = 0;
            if (TryQueryProcess(out ProcessMemoryCountersEx counters))
            {
                privateBytes = (long)counters.PrivateUsage;
                workingSet = (long)counters.WorkingSetSize;
            }
            else
            {
                privateBytes = ProcessPrivateBytes();
            }

            return new MemorySample(
                (long)status.AvailPhys, (long)status.TotalPhys, (long)status.AvailPageFile, privateBytes, workingSet);
        }

        if (LinuxMemory.TryRead(out MemorySample linux))
        {
            return linux;
        }

        // Last resort (macOS, a locked-down /proc): the GC's figures, which are only
        // refreshed by a collection, and no working set - so no paging signal.
        GCMemoryInfo gc = GC.GetGCMemoryInfo();
        long total = gc.TotalAvailableMemoryBytes;
        long available = Math.Max(0, total - gc.MemoryLoadBytes);
        return new MemorySample(available, total, available, ProcessPrivateBytes(), 0);
    }

    private static long ProcessPrivateBytes()
    {
        using var process = System.Diagnostics.Process.GetCurrentProcess();
        return process.PrivateMemorySize64;
    }

    private static bool TryQuery(out MemoryStatusEx status)
    {
        status = new MemoryStatusEx { Length = (uint)Marshal.SizeOf<MemoryStatusEx>() };
        return OperatingSystem.IsWindows() && GlobalMemoryStatusEx(ref status) && status.TotalPhys > 0;
    }

    private static bool TryQueryProcess(out ProcessMemoryCountersEx counters)
    {
        counters = new ProcessMemoryCountersEx { Cb = (uint)Marshal.SizeOf<ProcessMemoryCountersEx>() };
        return OperatingSystem.IsWindows()
               && K32GetProcessMemoryInfo(GetCurrentProcess(), ref counters, counters.Cb)
               && counters.PrivateUsage > 0;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GlobalMemoryStatusEx(ref MemoryStatusEx buffer);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool K32GetProcessMemoryInfo(IntPtr process, ref ProcessMemoryCountersEx counters, uint size);

    [LibraryImport("kernel32.dll")]
    private static partial IntPtr GetCurrentProcess();
}
