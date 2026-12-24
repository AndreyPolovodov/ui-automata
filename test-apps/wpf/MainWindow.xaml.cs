using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Threading;
using static Automata.TestApp.EventLog;

namespace Automata.TestApp;

record Row(string Name, int Qty);

static class Program
{
    [STAThread]
    static void Main(string[] args)
    {
        EventLog.Path = args.FirstOrDefault("");
        new Application().Run(new MainWindow());
    }
}

/// Same controls, initial state and log lines as the Avalonia app: the tests are shared.
public partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();
        grid1.ItemsSource = new[] { new Row("alpha", 1), new Row("beta", 2), new Row("gamma", 3) };
        grid1.SelectedIndex = 1;
        for (var i = 1; i <= 50; i++) list1.Items.Add($"Item {i}");

        btn1.Click += (_, _) => Write("click btn1");
        btn1.MouseEnter += (_, _) => Write("hover btn1");
        btn1.PreviewMouseDown += (_, e) =>
        {
            var half = e.GetPosition(btn1).X < btn1.ActualWidth / 2 ? "left" : "right";
            Write($"mouse btn1 {e.ChangedButton} x{e.ClickCount} {half}-half");
        };
        // Not Click: toggling through the accessibility API does not raise it.
        foreach (var toggle in new ToggleButton[] { cbOn, cbOff, cbMixed, tgl, radio1, radio2 })
        {
            toggle.Checked += (_, _) => Write($"toggle {toggle.Name}=True");
            toggle.Unchecked += (_, _) => Write($"toggle {toggle.Name}=False");
        }
        tb1.TextChanged += (_, _) => Write($"text tb1={tb1.Text}");
        tb1.GotKeyboardFocus += (_, _) => Write("focus tb1");
        combo1.SelectionChanged += (_, _) => Write($"combo {((ComboBoxItem)combo1.SelectedItem).Content}");
        combo1.DropDownOpened += (_, _) => Write("combo opened");
        combo1.DropDownClosed += (_, _) => Write("combo closed");
        combo2.AddHandler(TextBoxBase.TextChangedEvent,
            new TextChangedEventHandler((_, _) => Write($"text combo2={combo2.Text}")));
        // SelectionChanged bubbles, so only react to the tab control itself.
        tabs1.SelectionChanged += (_, e) =>
        {
            if (e.Source == tabs1) Write($"tab {((TabItem)tabs1.SelectedItem).Header}");
        };
        foreach (var node in new[] { node1, node2 })
        {
            node.Expanded += (_, _) => Write($"expand {node.Header}");
            node.Collapsed += (_, _) => Write($"collapse {node.Header}");
        }
        list1.AddHandler(ScrollViewer.ScrollChangedEvent, new ScrollChangedEventHandler((_, _) =>
        {
            var item = (FrameworkElement)list1.ItemContainerGenerator.ContainerFromIndex(39);
            var top = item.TranslatePoint(new Point(), list1).Y;
            if (top >= 0 && top + item.ActualHeight <= list1.ActualHeight) Write("Item 40 in viewport");
        }));
        menuOpen.Click += (_, _) => Write("menu menuOpen");
        link1.Click += (_, _) => Write("click link1");
        tbAuto.TextChanged += (_, _) => popup1.IsOpen = true;
        popupList.SelectionChanged += (_, _) =>
        {
            Write($"popup {((ListBoxItem)popupList.SelectedItem).Content}");
            popup1.IsOpen = false;
        };

        btnTitle.Click += (_, _) => { Title = "contract fixture 2"; Write("title"); };
        btnChild.Click += (_, _) => NewWindow("child window", this).Show();
        btnModal.Click += (_, _) => { NewWindow("child dialog", this).ShowDialog(); Write("modal closed"); };
        btnTopLevel.Click += (_, _) => NewWindow("top-level window", null).Show();
        btnLogin.Click += (_, _) => NewWindow("login dialog", null).ShowDialog();
        btnMessageBox.Click += (_, _) => { MessageBox.Show(this, "text", "message box"); Write("message box closed"); };

        Activated += (_, _) => Write("activated");
        StateChanged += (_, _) => Write($"state {WindowState}");
        Closed += (_, _) => Write("closed");

        // Changes the test does not cause itself.
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        timer.Tick += (_, _) =>
        {
            timer.Stop();
            btnLater.IsEnabled = true;
            tbLater.Text = "after";
            Write("timer");
        };
        ContentRendered += (_, _) => { Write("ready"); timer.Start(); };
    }

    static Window NewWindow(string title, Window? owner)
    {
        var button = new Button { Content = "done" };
        var window = new Window
        {
            Title = title, Width = 300, Height = 150, Owner = owner,
            // Not the button itself: WPF would name the window after it instead of Title.
            Content = new StackPanel { Children = { button } },
        };
        button.Click += (_, _) => { Write("click done"); window.Close(); };
        window.PreviewKeyDown += (_, e) =>
        {
            if (e.Key != Key.Enter || Keyboard.Modifiers != (ModifierKeys.Control | ModifierKeys.Shift)) return;
            Write("hotkey ctrl+shift+enter");
            window.Close();
        };
        return window;
    }
}
