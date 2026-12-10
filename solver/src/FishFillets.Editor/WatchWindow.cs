using System.Globalization;
using System.IO;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

using FishFillets.Physics;
using FishFillets.Search;

// FishFillets.Physics also defines an `Action` (the round pipeline's move/fall
// enum), so the delegate has to be named explicitly here.
using Action = System.Action;

namespace FishFillets.Editor;

/// <summary>
/// The live view of an A* search (<c>ffedit --watch</c>, started by
/// <c>ffsolve solve &lt;level&gt; --view</c>): the board of the node being
/// expanded or of the best node so far, the search's counters, and
/// pause/step.
///
/// <para>The pipe is the process's own standard streams: ffsolve writes
/// <see cref="ViewProtocol"/> lines (<c>hello</c>, <c>tick</c>..., <c>done</c>)
/// to our stdin and reads <c>pause</c>/<c>resume</c>/<c>step</c> from our
/// stdout. A background thread reads; everything else happens on the UI
/// thread. Read-only by design - the point is to watch what the search spends
/// its time on, not to steer it.</para>
///
/// <para>Ticks are coalesced: if the UI falls behind, only the newest pending
/// tick is drawn. Order is kept otherwise, so <c>hello</c> is always handled
/// before the first tick and <c>done</c> after the last.</para>
/// </summary>
internal sealed class WatchWindow : Window
{
    /// <summary>How much of the shown node's path is printed; the rest is behind Copy moves.</summary>
    private const int MovesShown = 80;

    private static readonly Brush PanelBrush = new SolidColorBrush(Color.FromRgb(24, 28, 36));
    private static readonly Brush TextBrush = new SolidColorBrush(Color.FromRgb(220, 224, 230));
    private static readonly Brush LabelBrush = new SolidColorBrush(Color.FromRgb(140, 150, 166));
    private static readonly Brush GoodBrush = new SolidColorBrush(Color.FromRgb(150, 220, 150));
    private static readonly Brush BadBrush = new SolidColorBrush(Color.FromRgb(255, 150, 140));
    private static readonly FontFamily Mono = new("Consolas");

    private readonly RoomView _view = new() { EmptyHint = "waiting for ffsolve..." };
    private readonly TextBlock _settings = new();
    private readonly TextBlock _stats = new();
    private readonly TextBlock _movesHeader = new();
    private readonly TextBlock _moves = new();
    private readonly TextBlock _result = new();
    private readonly TextBlock _status = new();
    private readonly Button _pauseButton;
    private readonly Button _stepButton;
    private readonly Button _copyButton;
    private readonly Button _showButton;
    private readonly Button _picturesButton;

    // Pipe -> UI hand-off; see the class remarks.
    private readonly Lock _pendingLock = new();
    private readonly List<ViewMessage> _pending = [];
    private bool _drainScheduled;

    // UI -> pipe. Commands come from the UI thread only, but the lock keeps a
    // future caller from interleaving two lines.
    private readonly Lock _outLock = new();
    private StreamWriter? _out;

    private Level? _level;
    private string _levelName = "";
    private HashSet<int>? _mobile;
    private LevelPictures? _pictures;
    private string _noPictures = "";
    private SolveSnapshot? _snapshot;
    private LiveBoard? _shownBoard;
    private SolveNode? _boardNode;
    private long _ticks; // received, counted on the reader thread (drawn ones may be fewer)
    private bool _showBest;
    private bool _paused;
    private bool _stepping;
    private bool _helloSeen;
    private bool _finished;
    private bool _disconnected;

    public WatchWindow()
    {
        Title = "ffsolve live view";
        Width = 1240;
        Height = 780;
        Background = new SolidColorBrush(Color.FromRgb(32, 36, 44));

        _pauseButton = Button("Pause", TogglePause);
        _stepButton = Button("Step", Step);
        _copyButton = Button("Copy moves", CopyMoves);
        _showButton = Button("Showing: current", ToggleShown);
        _picturesButton = Button("Pictures", TogglePictures);

        var root = new DockPanel();

        var bar = new ToolBar();
        bar.Items.Add(_pauseButton);
        bar.Items.Add(_stepButton);
        bar.Items.Add(new Separator());
        bar.Items.Add(_showButton);
        bar.Items.Add(_copyButton);
        bar.Items.Add(_picturesButton);
        bar.Items.Add(new Separator());
        bar.Items.Add(new TextBlock
        {
            Text = "  Space pause/resume   S step   B current/best   C copy moves   P pictures/squares",
            Foreground = Brushes.DimGray,
            VerticalAlignment = VerticalAlignment.Center,
        });
        root.Children.Add(bar);
        DockPanel.SetDock(bar, Dock.Top);

        _status.Foreground = Brushes.Gainsboro;
        _status.Margin = new Thickness(8, 4, 8, 6);
        _status.TextTrimming = TextTrimming.CharacterEllipsis;
        root.Children.Add(_status);
        DockPanel.SetDock(_status, Dock.Bottom);

        UIElement panel = BuildPanel();
        root.Children.Add(panel);
        DockPanel.SetDock(panel, Dock.Right);

        root.Children.Add(_view);
        Content = root;

        PreviewKeyDown += OnKeyDown;
        UpdateButtons();
        Report("waiting for ffsolve - start a live view with:  ffsolve solve <level> --view");

        StartPipe();
    }

    private UIElement BuildPanel()
    {
        var stack = new StackPanel { Margin = new Thickness(12, 10, 12, 10) };

        _settings.Foreground = LabelBrush;
        _settings.TextWrapping = TextWrapping.Wrap;
        _settings.Margin = new Thickness(0, 0, 0, 10);
        stack.Children.Add(_settings);

        _stats.FontFamily = Mono;
        _stats.FontSize = 13;
        _stats.Foreground = TextBrush;
        stack.Children.Add(_stats);

        _result.FontFamily = Mono;
        _result.FontSize = 13;
        _result.FontWeight = FontWeights.Bold;
        _result.TextWrapping = TextWrapping.Wrap;
        _result.Margin = new Thickness(0, 10, 0, 0);
        stack.Children.Add(_result);

        _movesHeader.Foreground = LabelBrush;
        _movesHeader.Margin = new Thickness(0, 14, 0, 4);
        stack.Children.Add(_movesHeader);

        _moves.FontFamily = Mono;
        _moves.FontSize = 13;
        _moves.Foreground = TextBrush;
        _moves.TextWrapping = TextWrapping.Wrap;
        stack.Children.Add(_moves);

        return new Border
        {
            Width = 330,
            Background = PanelBrush,
            Child = new ScrollViewer { Content = stack, VerticalScrollBarVisibility = ScrollBarVisibility.Auto },
        };
    }

    private static Button Button(string text, Action action)
    {
        // Not focusable: Space is the pause key, and a focused button would
        // also take it as a click.
        var button = new Button
        {
            Content = text,
            Padding = new Thickness(10, 2, 10, 2),
            Margin = new Thickness(2, 0, 2, 0),
            Focusable = false,
        };
        button.Click += (_, _) => action();
        return button;
    }

    // ------------------------------------------------------------------ pipe --

    /// <summary>
    /// Opens our standard streams and starts the reader. Started without a
    /// pipe (double-clicked, or from a shell), stdin is empty or absent and the
    /// reader just sees end-of-stream at once - <see cref="OnDisconnected"/>
    /// then shows how to start a live view properly.
    /// </summary>
    private void StartPipe()
    {
        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        try
        {
            _out = new StreamWriter(Console.OpenStandardOutput(), utf8) { AutoFlush = true };
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or NotSupportedException)
        {
            _out = null; // nowhere to send commands; the view still works
        }

        var reader = new Thread(() => ReadLoop(utf8))
        {
            IsBackground = true, // never keeps the process alive after the window closes
            Name = "ffsolve pipe reader",
        };
        reader.Start();
    }

    private void ReadLoop(Encoding encoding)
    {
        try
        {
            using var input = new StreamReader(Console.OpenStandardInput(), encoding);
            while (input.ReadLine() is { } line)
            {
                if (ViewProtocol.TryRead(line, out ViewMessage? message))
                {
                    Enqueue(message);
                }
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or UnauthorizedAccessException)
        {
            // A broken pipe is just the solver going away.
        }

        Dispatcher.BeginInvoke(OnDisconnected);
    }

    /// <summary>
    /// Queues a message for the UI thread. A tick replaces a tick still waiting
    /// at the end of the queue, so a slow UI shows the newest board rather than
    /// falling ever further behind.
    /// </summary>
    private void Enqueue(ViewMessage message)
    {
        if (message.Type == ViewProtocol.Tick)
        {
            Interlocked.Increment(ref _ticks);
        }

        lock (_pendingLock)
        {
            if (message.Type == ViewProtocol.Tick && _pending.Count > 0 && _pending[^1].Type == ViewProtocol.Tick)
            {
                _pending[^1] = message;
            }
            else
            {
                _pending.Add(message);
            }

            if (_drainScheduled)
            {
                return;
            }

            _drainScheduled = true;
        }

        // Below input and render priority, which is what lets ticks pile up
        // (and coalesce) instead of starving the window.
        Dispatcher.BeginInvoke(DispatcherPriority.Background, Drain);
    }

    private void Drain()
    {
        ViewMessage[] batch;
        lock (_pendingLock)
        {
            batch = [.. _pending];
            _pending.Clear();
            _drainScheduled = false;
        }

        foreach (ViewMessage message in batch)
        {
            switch (message.Type)
            {
                case ViewProtocol.Hello:
                    OnHello(message);
                    break;
                case ViewProtocol.Tick when message.Snapshot is not null:
                    OnTick(message.Snapshot);
                    break;
                case ViewProtocol.Done:
                    OnDone(message);
                    break;
            }
        }
    }

    private void Send(string type)
    {
        lock (_outLock)
        {
            if (_out is null)
            {
                return;
            }

            try
            {
                ViewProtocol.Write(_out, ViewProtocol.Command(type));
            }
            catch (Exception ex) when (ex is IOException or ObjectDisposedException)
            {
                _out = null; // the solver is gone; nothing more to tell it
            }
        }
    }

    // -------------------------------------------------------------- messages --

    private void OnHello(ViewMessage hello)
    {
        _helloSeen = true;
        _levelName = hello.Level ?? "";
        _mobile = hello.Mobile is null ? null : [.. hello.Mobile];
        Title = $"ffsolve live view - {_levelName}";
        _settings.Text = hello.Settings ?? "";

        try
        {
            string levelsDir = hello.LevelsDir ?? Corpus.Resolve().LevelsDir;
            LevelJson json = LevelLoader.LoadFile(Path.Combine(levelsDir, _levelName + ".json"));
            _level = Level.Build(json);
            _pictures = LevelPictures.TryLoad(levelsDir, json, out _noPictures);
            _view.EmptyHint = "waiting for the first snapshot...";
            Report($"watching {_levelName}: {_level.Width}x{_level.Height}, " +
                   $"{_level.ModelCount} models, {_mobile?.Count.ToString(CultureInfo.InvariantCulture) ?? "all"} mobile - " +
                   (_pictures?.Summary ?? $"squares: {_noPictures}"));
        }
        catch (Exception ex)
        {
            _level = null;
            _pictures = null;
            _view.EmptyHint = $"could not load level '{_levelName}'";
            Report($"could not load level '{_levelName}': {ex.Message}", BadBrush);
        }

        // Pictures by default whenever there are any.
        _view.BackgroundPicture = _pictures?.Background;
        _view.PictureCell = _pictures?.Cell ?? 15;
        _view.ShowPictures = _pictures is not null;
        UpdateButtons();
        _view.InvalidateVisual();
    }

    private void OnTick(SolveSnapshot snapshot)
    {
        _snapshot = snapshot;
        _stepping = false;
        ShowSnapshot();
    }

    private void OnDone(ViewMessage done)
    {
        _finished = true;
        string length = done.Length is { } l ? $"{l} moves" : "no solution";
        string bound = done.Bound is { } b ? $", bound {b}" : "";
        _result.Text = done.Solved == true
            ? $"SOLVED: {length}{bound}\n{done.Status}"
            : $"NOT SOLVED{bound}\n{done.Status}";
        _result.Foreground = done.Solved == true ? GoodBrush : BadBrush;
        Report($"search finished ({done.Status}) - the window stays open");
        UpdateButtons();
        ShowSnapshot();
    }

    private void OnDisconnected()
    {
        _disconnected = true;
        if (!_helloSeen)
        {
            _view.EmptyHint = "no solver connected - run:  ffsolve solve <level> --view";
            _view.InvalidateVisual();
            Report("no solver connected. The live view is started by ffsolve:  ffsolve solve <level> --view");
        }
        else if (!_finished)
        {
            _result.Text = "solver disconnected";
            _result.Foreground = BadBrush;
            Report("solver disconnected before it finished - the window stays open", BadBrush);
        }

        UpdateButtons();
        ShowSnapshot();
    }

    // --------------------------------------------------------------- display --

    private SolveNode? ShownNode => _snapshot is null ? null : _showBest ? _snapshot.Best ?? _snapshot.Current : _snapshot.Current;

    /// <summary>Redraws the board, counters and path from the latest snapshot.</summary>
    private void ShowSnapshot()
    {
        _showButton.Content = _showBest ? "Showing: best (lowest h)" : "Showing: current";

        SolveSnapshot? snapshot = _snapshot;
        SolveNode? node = ShownNode;
        if (snapshot is null || node is null)
        {
            _stats.Text = "";
            return;
        }

        // Only a new node makes a new board: redrawing the same one would diff
        // it against itself and wipe the changed-cell outline.
        if (_level is not null && !ReferenceEquals(node, _boardNode))
        {
            _boardNode = node;
            var board = new LiveBoard(_level, node, _mobile, _pictures);
            _view.Highlight = board.ChangedSince(_shownBoard);
            _view.Board = board;
            _shownBoard = board;
        }

        string which = _showBest && snapshot.Best is not null ? "best" : "current";
        var stats = new StringBuilder();
        Line(stats, "elapsed", $"{snapshot.Elapsed:0.0} s");
        Line(stats, "f bound", $"{snapshot.F}");
        Line(stats, "node", $"{which}  g {node.G}  h {node.H}");
        Line(stats, "g + h", $"{node.G + node.H}");
        Line(stats, "expanded", $"{snapshot.Expanded:N0}");
        Line(stats, "stored", $"{snapshot.Stored:N0}");
        Line(stats, "rate", $"{snapshot.Rate / 1000:N1} k/s");
        Line(stats, "memory", $"{FormatBytes(snapshot.MemoryBytes)}");
        Line(stats, "state", $"{StateText(snapshot)}");
        Line(stats, "ticks", $"{Interlocked.Read(ref _ticks):N0}");
        if (snapshot.Best is { } best && !_showBest)
        {
            Line(stats, "best", $"g {best.G}  h {best.H}");
        }

        _stats.Text = stats.ToString().TrimEnd();

        string moves = node.Moves;
        _movesHeader.Text = moves.Length > MovesShown
            ? $"path: {moves.Length} moves (last {MovesShown})"
            : $"path: {moves.Length} moves";
        _moves.Text = moves.Length > MovesShown ? "..." + moves[^MovesShown..] : moves;
    }

    private string StateText(SolveSnapshot snapshot)
    {
        if (_finished)
        {
            return "finished";
        }

        if (_disconnected)
        {
            return "disconnected";
        }

        // Our own intent first: the snapshot's flag is only news once a
        // command has taken effect (a pause lands after the next snapshot).
        if (!_paused)
        {
            return "running";
        }

        if (_stepping)
        {
            return "stepping...";
        }

        return snapshot.Paused ? "PAUSED" : "pausing...";
    }

    /// <summary>One stats row; invariant culture so the numbers read like ffsolve's own progress line.</summary>
    private static void Line(StringBuilder text, string label, FormattableString value) =>
        text.Append(CultureInfo.InvariantCulture, $"{label,-9} {value.ToString(CultureInfo.InvariantCulture)}\n");

    private static string FormatBytes(long bytes) => bytes >= 1L << 30
        ? string.Create(CultureInfo.InvariantCulture, $"{bytes / (double)(1L << 30):0.00} GB")
        : string.Create(CultureInfo.InvariantCulture, $"{bytes / (double)(1L << 20):0.0} MB");

    private void Report(string message, Brush? brush = null)
    {
        _status.Text = message;
        _status.Foreground = brush ?? Brushes.Gainsboro;
    }

    // -------------------------------------------------------------- commands --

    private bool Live => _helloSeen && !_finished && !_disconnected;

    private void TogglePause()
    {
        if (!Live)
        {
            return;
        }

        _paused = !_paused;
        _stepping = false;
        Send(_paused ? ViewProtocol.Pause : ViewProtocol.Resume);
        UpdateButtons();
        ShowSnapshot();
    }

    private void Step()
    {
        if (!Live || !_paused)
        {
            return;
        }

        _stepping = true;
        Send(ViewProtocol.Step);
        ShowSnapshot();
    }

    private void ToggleShown()
    {
        _showBest = !_showBest;
        ShowSnapshot();
    }

    private void TogglePictures()
    {
        if (_pictures is null)
        {
            Report(_helloSeen ? $"no pictures for {_levelName}: {_noPictures}" : "no level yet", BadBrush);
            return;
        }

        _view.ShowPictures = !_view.ShowPictures;
        UpdateButtons();
        _view.InvalidateVisual();
    }

    private void CopyMoves()
    {
        if (ShownNode is not { } node)
        {
            return;
        }

        try
        {
            Clipboard.SetText(node.Moves);
            Report($"copied {node.Moves.Length} moves of the {(_showBest ? "best" : "current")} node");
        }
        catch (System.Runtime.InteropServices.ExternalException ex)
        {
            Report($"could not copy: {ex.Message}", BadBrush); // clipboard held by another process
        }
    }

    private void UpdateButtons()
    {
        _pauseButton.Content = _paused ? "Resume" : "Pause";
        _pauseButton.IsEnabled = Live;
        _stepButton.IsEnabled = Live && _paused;
        _picturesButton.Content = _view.ShowPictures ? "Pictures" : "Squares";
        _picturesButton.ToolTip = _pictures is null && _helloSeen ? $"no pictures: {_noPictures}" : "P: pictures/squares";
    }

    private void OnKeyDown(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Space:
                TogglePause();
                break;
            case Key.S:
                Step();
                break;
            case Key.B:
                ToggleShown();
                break;
            case Key.C:
                CopyMoves();
                break;
            case Key.P:
                TogglePictures();
                break;
            default:
                return;
        }

        e.Handled = true;
    }
}
