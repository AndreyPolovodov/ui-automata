namespace Automata.TestApp;

/// One line per event. The tests read this file as evidence independent of the backend.
static class EventLog
{
    public static string Path = "";
    public static void Write(string line)
    {
        if (Path != "") System.IO.File.AppendAllText(Path, line + "\n");
    }
}
