using System.ComponentModel;
using System.Diagnostics;
using System.Text;

using FishFillets.Search;

namespace FishFillets.Cli;

/// <summary>
/// <c>ffsolve solve --view</c>: the pipe to the live viewer (<c>ffedit --watch</c>),
/// a separate WPF process, so ffsolve itself stays a plain net11.0 Native AOT
/// console app. It speaks <see cref="ViewProtocol"/> only (source-generated
/// JSON - no reflection).
///
/// <para>The one rule is that the viewer can never hurt the solve. It may be
/// missing, exit at once, be closed half way, or stop reading; in every case
/// the search runs on and finishes in the console as it would without
/// <c>--view</c>. Hence the threading:</para>
/// <list type="bullet">
/// <item>The <see cref="SolveObserver.Snapshot"/> callback runs on the solver
///   thread. It only drops the snapshot into a one-slot mailbox
///   (<see cref="LatestSlot{T}"/>) - never blocks, never throws.</item>
/// <item>A writer thread writes <c>hello</c>, then whatever the mailbox holds
///   as it gets to it. A viewer that lags just misses the ticks in between;
///   one that hangs blocks this thread, not the search.</item>
/// <item>A reader thread maps the viewer's <c>pause</c>/<c>resume</c>/<c>step</c>
///   lines onto the observer.</item>
/// <item>Any broken pipe or end of the viewer's output marks the link dead and
///   resumes the observer, so a closed window never leaves the solve paused.</item>
/// </list>
/// <para>After the solve, <see cref="Finish"/> drains the mailbox, writes
/// <c>done</c> and closes the viewer's input - but leaves the viewer running, so
/// the final state stays on screen.</para>
/// </summary>
public sealed class ViewerLink : IDisposable
{
    /// <summary>The viewer executable's file name.</summary>
    public const string ViewerFileName = "ffedit.exe";

    /// <summary>How long <see cref="Finish"/> waits for the writer to drain before giving up on a stuck viewer.</summary>
    private static readonly TimeSpan DrainTimeout = TimeSpan.FromSeconds(5);

    private readonly Process _process;
    private readonly ViewMessage _hello;
    private readonly Action<string> _log;
    private readonly LatestSlot<ViewMessage> _slot = new();
    private readonly Thread _writer;
    private readonly Thread _reader;
    private readonly Thread _errors;
    private ViewMessage? _done;
    private int _dead;
    private int _finished;

    private ViewerLink(Process process, SolveObserver observer, ViewMessage hello, Action<string> log)
    {
        _process = process;
        _hello = hello;
        _log = log;
        Observer = observer;
        observer.Snapshot = OnSnapshot;
        _writer = new Thread(WriteLoop) { IsBackground = true, Name = "viewer writer" };
        _reader = new Thread(ReadLoop) { IsBackground = true, Name = "viewer reader" };
        _errors = new Thread(ForwardErrors) { IsBackground = true, Name = "viewer stderr" };
    }

    /// <summary>The observer to put in <see cref="SolveOptions.Observer"/>; its snapshots go to the viewer.</summary>
    public SolveObserver Observer { get; }

    /// <summary>False once the viewer has gone (closed, crashed or stopped accepting input).</summary>
    public bool IsAlive => Volatile.Read(ref _dead) == 0;

    /// <summary>Ticks overwritten in the mailbox before the writer got to them (the viewer lagged).</summary>
    public long DroppedTicks => _slot.Dropped;

    /// <summary>
    /// Finds the viewer, in this order: <paramref name="explicitPath"/> when
    /// given (and nothing else - an explicit choice that does not exist is
    /// reported, not silently replaced); <c>ffedit.exe</c> next to the running
    /// ffsolve (<paramref name="baseDir"/>); then the editor's own build output
    /// under the repository root, Release before Debug. The root is found as
    /// <see cref="Physics.Corpus"/> finds it: the first ancestor of a
    /// <paramref name="searchStarts"/> entry holding both <c>solver/levels</c>
    /// and <c>legacy/solution</c>.
    /// </summary>
    /// <param name="tried">Every path looked at, in order, for the "not found" message.</param>
    /// <returns>The viewer's full path, or null when none of the candidates exists.</returns>
    public static string? FindViewer(
        string? explicitPath, string baseDir, IEnumerable<string> searchStarts, out List<string> tried)
    {
        tried = [];
        if (explicitPath is not null)
        {
            string full = Path.GetFullPath(explicitPath);
            tried.Add(full);
            return File.Exists(full) ? full : null;
        }

        var candidates = new List<string> { Path.Combine(baseDir, ViewerFileName) };
        foreach (string start in searchStarts)
        {
            if (FindRepoRoot(start) is { } root)
            {
                string bin = Path.Combine(root, "solver", "src", "FishFillets.Editor", "bin");
                candidates.Add(Path.Combine(bin, "Release", "net11.0-windows", ViewerFileName));
                candidates.Add(Path.Combine(bin, "Debug", "net11.0-windows", ViewerFileName));
            }
        }

        foreach (string candidate in candidates)
        {
            string full = Path.GetFullPath(candidate);
            if (tried.Contains(full, StringComparer.OrdinalIgnoreCase))
            {
                continue;
            }

            tried.Add(full);
            if (File.Exists(full))
            {
                return full;
            }
        }

        return null;
    }

    private static string? FindRepoRoot(string start)
    {
        var dir = new DirectoryInfo(start);
        while (dir is not null)
        {
            if (Directory.Exists(Path.Combine(dir.FullName, "solver", "levels"))
                && Directory.Exists(Path.Combine(dir.FullName, "legacy", "solution")))
            {
                return dir.FullName;
            }

            dir = dir.Parent;
        }

        return null;
    }

    /// <summary>
    /// Locates and starts the viewer (<c>&lt;exe&gt; --watch</c>) and hooks it to a
    /// new <see cref="SolveObserver"/>. Returns null - after saying why through
    /// <paramref name="log"/> - when the viewer is missing or will not start;
    /// the caller then solves without a view.
    /// </summary>
    public static ViewerLink? Start(string? explicitPath, double seconds, ViewMessage hello, Action<string> log)
    {
        string? exe = FindViewer(
            explicitPath, AppContext.BaseDirectory, [AppContext.BaseDirectory, Directory.GetCurrentDirectory()],
            out List<string> tried);
        if (exe is null)
        {
            log("view       viewer not found - solving without the view. Looked for:");
            foreach (string path in tried)
            {
                log($"             {path}");
            }

            log(explicitPath is null
                ? "           build it from solver/ with:  dotnet build src\\FishFillets.Editor -c Release" +
                  "  (scripts\\build-solver.ps1 builds it too)"
                : "           check the --viewer path");
            return null;
        }

        var info = new ProcessStartInfo(exe)
        {
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            // No byte-order mark: the viewer parses each line as JSON, and a BOM
            // in front of the first one would make hello unreadable.
            StandardInputEncoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
            StandardOutputEncoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
            // The viewer outlives ffsolve (it keeps showing the final state), so it
            // must not hold any of ffsolve's own handles: with ffsolve's output
            // piped (`| tee`, a script capturing it), an inherited copy of that
            // pipe would keep the reader waiting until the window is closed. An
            // empty list passes the viewer its three standard handles only, and
            // stderr is redirected (and forwarded below) for the same reason.
            InheritedHandles = [],
            RedirectStandardError = true,
            StandardErrorEncoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
        };
        info.ArgumentList.Add("--watch");

        Process? process;
        try
        {
            process = Process.Start(info);
        }
        catch (Exception ex) when (ex is Win32Exception or InvalidOperationException or IOException)
        {
            log($"view       could not start {exe} ({ex.Message}) - solving without the view");
            return null;
        }

        if (process is null)
        {
            log($"view       could not start {exe} - solving without the view");
            return null;
        }

        log($"view       {exe} (pause/step in the window; closing it does not stop the solve)");
        var link = new ViewerLink(process, new SolveObserver { Seconds = seconds }, hello, log);
        link._writer.Start();
        link._reader.Start();
        link._errors.Start();
        return link;
    }

    /// <summary>Solver thread: hand the snapshot to the writer. Cheap, non-blocking, never throws.</summary>
    private void OnSnapshot(SolveSnapshot snapshot)
    {
        if (IsAlive)
        {
            _slot.Post(ViewProtocol.TickMessage(snapshot));
        }
    }

    private void WriteLoop()
    {
        try
        {
            StreamWriter input = _process.StandardInput;
            ViewProtocol.Write(input, _hello);
            while (_slot.Take(out ViewMessage? tick))
            {
                ViewProtocol.Write(input, tick);
            }

            // Mailbox completed: by Finish (done is set, write it after the last
            // tick) or by MarkDead (nothing more to say).
            if (IsAlive && Volatile.Read(ref _done) is { } done)
            {
                ViewProtocol.Write(input, done);
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
        {
            MarkDead("its input closed");
        }
    }

    private void ReadLoop()
    {
        try
        {
            StreamReader output = _process.StandardOutput;
            while (output.ReadLine() is { } line)
            {
                if (!ViewProtocol.TryRead(line, out ViewMessage? message))
                {
                    continue;
                }

                bool wasPaused = Observer.IsPaused;
                if (!ViewProtocol.Apply(message, Observer) || Volatile.Read(ref _finished) != 0)
                {
                    continue;
                }

                switch (message.Type)
                {
                    case ViewProtocol.Pause when !wasPaused:
                        _log("  paused (viewer)");
                        break;
                    case ViewProtocol.Resume when wasPaused:
                        _log("  resumed");
                        break;
                    case ViewProtocol.Step:
                        _log("  step (viewer)");
                        break;
                }
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
        {
            // Same as end of stream: the viewer is gone.
        }

        MarkDead("window closed");
    }

    /// <summary>Passes whatever the viewer writes to its stderr on to ffsolve's (see the start info for why it is redirected).</summary>
    private void ForwardErrors()
    {
        try
        {
            StreamReader errors = _process.StandardError;
            while (errors.ReadLine() is { } line)
            {
                Console.Error.WriteLine($"  viewer: {line}");
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
        {
            // The viewer is gone; the reader thread reports that.
        }
    }

    /// <summary>
    /// The viewer is gone: stop sending, and make sure it cannot leave the
    /// search paused. Idempotent and safe from any thread.
    /// </summary>
    private void MarkDead(string why)
    {
        if (Interlocked.Exchange(ref _dead, 1) != 0)
        {
            return;
        }

        bool wasPaused = Observer.IsPaused;
        Observer.Resume();
        _slot.Complete();
        if (Volatile.Read(ref _finished) == 0)
        {
            _log($"  viewer gone ({why}) - solving on without the view" + (wasPaused ? ", resumed" : ""));
        }
    }

    /// <summary>
    /// After the solve (solved or not): sends the last pending tick and
    /// <paramref name="done"/>, then closes the viewer's input. The viewer keeps
    /// running with the final state on screen; nothing waits for it to exit. A
    /// viewer that does not take the lines within a few seconds is left as is.
    /// </summary>
    public void Finish(ViewMessage done)
    {
        if (Interlocked.Exchange(ref _finished, 1) != 0)
        {
            return;
        }

        Volatile.Write(ref _done, done);
        _slot.Complete();
        if (!_writer.Join(DrainTimeout))
        {
            // Stuck in a write to a viewer that stopped reading. Closing the pipe
            // under a pending write could block too; the process exit cleans up.
            return;
        }

        try
        {
            _process.StandardInput.Close();
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
        {
            // Already gone - nothing to close.
        }
    }

    /// <summary>
    /// Ends the link if <see cref="Finish"/> was never reached (the solve
    /// threw): the viewer is told it was aborted. The <see cref="Process"/> is
    /// deliberately not disposed: that would close the viewer's output under
    /// the reader thread's pending read (and its input under a stuck write),
    /// which can block; ffsolve's exit releases the handles instead.
    /// </summary>
    public void Dispose() => Finish(ViewProtocol.DoneMessage(false, null, null, "aborted"));
}

/// <summary>
/// A one-item mailbox between a producer that must never wait and a consumer
/// that may be slow: <see cref="Post"/> replaces whatever is still waiting, so
/// the consumer always gets the latest item and the ones it was too slow for
/// are dropped. Used for the viewer's ticks (<see cref="ViewerLink"/>), where
/// only the newest snapshot is worth drawing.
/// </summary>
public sealed class LatestSlot<T>
    where T : class
{
    private readonly object _gate = new();
    private T? _item;
    private bool _completed;
    private long _dropped;

    /// <summary>Items replaced before they were taken.</summary>
    public long Dropped
    {
        get
        {
            lock (_gate)
            {
                return _dropped;
            }
        }
    }

    /// <summary>Puts <paramref name="item"/> in the slot, replacing a waiting one. Ignored after <see cref="Complete"/>.</summary>
    public void Post(T item)
    {
        lock (_gate)
        {
            if (_completed)
            {
                return;
            }

            if (_item is not null)
            {
                _dropped++;
            }

            _item = item;
            Monitor.Pulse(_gate);
        }
    }

    /// <summary>
    /// Waits for an item and takes it. After <see cref="Complete"/>, still
    /// returns the item that was waiting, then false.
    /// </summary>
    public bool Take([System.Diagnostics.CodeAnalysis.NotNullWhen(true)] out T? item)
    {
        lock (_gate)
        {
            while (_item is null && !_completed)
            {
                Monitor.Wait(_gate);
            }

            item = _item;
            _item = null;
            return item is not null;
        }
    }

    /// <summary>No more items: wakes a waiting <see cref="Take"/>, which drains the slot and then returns false.</summary>
    public void Complete()
    {
        lock (_gate)
        {
            _completed = true;
            Monitor.PulseAll(_gate);
        }
    }
}
