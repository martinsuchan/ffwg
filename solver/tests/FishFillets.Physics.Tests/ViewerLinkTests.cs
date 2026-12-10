using FishFillets.Cli;

namespace FishFillets.Physics.Tests;

/// <summary>
/// <c>solve --view</c>'s pipe end (<see cref="ViewerLink"/>): where it looks for
/// the viewer, and the one-slot mailbox that keeps a slow viewer from ever
/// holding up the search. The process side is covered by a manual smoke run
/// with a fake viewer exe passed as `--viewer`.
/// </summary>
[TestClass]
public sealed class ViewerLinkTests
{
    private string _root = "";

    [TestInitialize]
    public void CreateTree()
    {
        _root = Path.Combine(Path.GetTempPath(), "ffsolve-viewer-" + Guid.NewGuid().ToString("N"));

        // A fake repository: the two directories Corpus recognises a root by.
        Directory.CreateDirectory(Path.Combine(_root, "repo", "solver", "levels"));
        Directory.CreateDirectory(Path.Combine(_root, "repo", "legacy", "solution"));
        Directory.CreateDirectory(Path.Combine(_root, "repo", "solver", "src", "FishFillets.Cli", "bin"));
        Directory.CreateDirectory(Path.Combine(_root, "elsewhere"));
    }

    [TestCleanup]
    public void DeleteTree() => Directory.Delete(_root, recursive: true);

    private string Repo(params string[] parts) => Path.Combine([_root, "repo", .. parts]);

    private string EditorBuild(string configuration) =>
        Repo("solver", "src", "FishFillets.Editor", "bin", configuration, "net11.0-windows", ViewerLink.ViewerFileName);

    private static void Touch(string path)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, "");
    }

    [TestMethod]
    public void ExplicitPath_IsTheOnlyCandidate()
    {
        string given = Path.Combine(_root, "elsewhere", "viewer.exe");
        Touch(EditorBuild("Release"));

        Assert.IsNull(ViewerLink.FindViewer(given, Repo("solver", "src", "FishFillets.Cli", "bin"), [Repo()], out List<string> tried),
            "a missing explicit viewer is reported, not replaced by the build output");
        CollectionAssert.AreEqual(new[] { given }, tried);

        Touch(given);
        Assert.AreEqual(given, ViewerLink.FindViewer(given, Repo(), [Repo()], out _));
    }

    [TestMethod]
    public void NextToFfsolve_BeatsTheBuildOutput()
    {
        string baseDir = Repo("solver", "src", "FishFillets.Cli", "bin");
        string beside = Path.Combine(baseDir, ViewerLink.ViewerFileName);
        Touch(beside);
        Touch(EditorBuild("Release"));

        Assert.AreEqual(beside, ViewerLink.FindViewer(null, baseDir, [baseDir], out _));
    }

    [TestMethod]
    public void BuildOutput_ReleaseThenDebug_UnderTheRepoRoot()
    {
        string baseDir = Repo("solver", "src", "FishFillets.Cli", "bin");

        Assert.IsNull(ViewerLink.FindViewer(null, baseDir, [baseDir, Path.Combine(_root, "elsewhere")], out List<string> tried));
        CollectionAssert.AreEqual(
            new[] { Path.Combine(baseDir, ViewerLink.ViewerFileName), EditorBuild("Release"), EditorBuild("Debug") },
            tried,
            "beside ffsolve, then the editor's Release and Debug output; a start outside any repo adds nothing");

        Touch(EditorBuild("Debug"));
        Assert.AreEqual(EditorBuild("Debug"), ViewerLink.FindViewer(null, baseDir, [baseDir], out _));

        Touch(EditorBuild("Release"));
        Assert.AreEqual(EditorBuild("Release"), ViewerLink.FindViewer(null, baseDir, [baseDir], out _));
    }

    [TestMethod]
    public void LatestSlot_KeepsOnlyTheNewest()
    {
        var slot = new LatestSlot<string>();
        slot.Post("a");
        slot.Post("b");
        slot.Post("c");

        Assert.IsTrue(slot.Take(out string? item));
        Assert.AreEqual("c", item);
        Assert.AreEqual(2, slot.Dropped);
    }

    [TestMethod]
    public void LatestSlot_CompleteDrainsThenEnds()
    {
        var slot = new LatestSlot<string>();
        slot.Post("last");
        slot.Complete();
        slot.Post("ignored");

        Assert.IsTrue(slot.Take(out string? item), "what was waiting is still delivered");
        Assert.AreEqual("last", item);
        Assert.IsFalse(slot.Take(out _));
        Assert.IsFalse(slot.Take(out _), "and stays ended");
    }

    [TestMethod]
    public void LatestSlot_TakeWaitsForAPostOrComplete()
    {
        var slot = new LatestSlot<string>();
        string? got = null;
        var consumer = new Thread(() =>
        {
            while (slot.Take(out string? item))
            {
                got = item;
            }
        });
        consumer.Start();

        Thread.Sleep(50);
        slot.Post("x");
        slot.Complete();
        Assert.IsTrue(consumer.Join(TimeSpan.FromSeconds(5)), "Complete must wake the consumer");
        Assert.AreEqual("x", got);
    }
}
