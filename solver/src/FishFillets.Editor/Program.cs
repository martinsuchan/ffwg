using System.Windows;

namespace FishFillets.Editor;

/// <summary>
/// Entry point. The application object is created here rather than through an
/// App.xaml ApplicationDefinition, so the whole UI stays plain C#.
/// </summary>
internal static class Program
{
    /// <param name="args">
    /// <c>--watch</c> opens the live view of a running search instead of the
    /// editor; <c>ffsolve solve &lt;level&gt; --view</c> starts it that way, with
    /// the pipe on our standard streams (see <see cref="WatchWindow"/>).
    /// </param>
    [STAThread]
    public static int Main(string[] args)
    {
        var application = new Application { ShutdownMode = ShutdownMode.OnMainWindowClose };
        Window window = args.Contains("--watch", StringComparer.OrdinalIgnoreCase) ? new WatchWindow() : new EditorWindow();
        return application.Run(window);
    }
}
