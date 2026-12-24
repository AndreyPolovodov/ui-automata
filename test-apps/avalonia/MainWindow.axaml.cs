using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Controls.Primitives;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Markup.Xaml.Styling;
using Avalonia.Themes.Simple;
using Avalonia.Threading;
using static Automata.TestApp.EventLog;

namespace Automata.TestApp;

record Row(string Name, int Qty);

class App : Application
{
    [STAThread]
    static void Main(string[] args)
    {
        EventLog.Path = args.FirstOrDefault("");
        AppBuilder.Configure<App>().UsePlatformDetect().StartWithClassicDesktopLifetime(args);
    }

    public override void Initialize()
    {
        Styles.Add(new SimpleTheme());
        Styles.Add(new StyleInclude((Uri?)null) { Source = new("avares://Avalonia.Controls.DataGrid/Themes/Simple.xaml") });
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop) desktop.MainWindow = new MainWindow();
    }
}

/// Same controls, initial state and log lines as the WPF app: the tests are shared.
public partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();
        grid1.ItemsSource = new[] { new Row("alpha", 1), new Row("beta", 2), new Row("gamma", 3) };
        grid1.SelectedIndex = 1;
        for (var i = 1; i <= 50; i++) list1.Items.Add($"Item {i}");

        btn1.Click += (_, _) => Write("click btn1");
        btn1.PointerEntered += (_, _) => Write("hover btn1");
        btn1.AddHandler(PointerPressedEvent, (_, e) =>
        {
            var point = e.GetCurrentPoint(btn1);
            var button = point.Properties.PointerUpdateKind.GetMouseButton();
            var half = point.Position.X < btn1.Bounds.Width / 2 ? "left" : "right";
            Write($"mouse btn1 {button} x{e.ClickCount} {half}-half");
        }, RoutingStrategies.Tunnel);
        foreach (var toggle in new ToggleButton[] { cbOn, cbOff, cbMixed, tgl, radio1, radio2 })
            toggle.IsCheckedChanged += (_, _) => Write($"toggle {toggle.Name}={toggle.IsChecked}");
        tb1.TextChanged += (_, _) => Write($"text tb1={tb1.Text}");
        tb1.GotFocus += (_, _) => Write("focus tb1");
        combo1.SelectionChanged += (_, _) => Write($"combo {((ComboBoxItem)combo1.SelectedItem!).Content}");
        combo1.DropDownOpened += (_, _) => Write("combo opened");
        combo1.DropDownClosed += (_, _) => Write("combo closed");
        OnChange(combo2, ComboBox.TextProperty, () => Write($"text combo2={combo2.Text}"));
        // SelectionChanged bubbles, so only react to the tab control itself.
        tabs1.SelectionChanged += (_, e) =>
        {
            if (e.Source == tabs1) Write($"tab {((TabItem)tabs1.SelectedItem!).Header}");
        };
        foreach (var node in new[] { node1, node2 })
            OnChange(node, TreeViewItem.IsExpandedProperty,
                () => Write($"{(node.IsExpanded ? "expand" : "collapse")} {node.Header}"));
        list1.AddHandler(ScrollViewer.ScrollChangedEvent, (_, _) =>
        {
            var item = list1.ContainerFromIndex(39);
            var top = item?.TranslatePoint(default, list1)?.Y;
            if (top >= 0 && top + item!.Bounds.Height <= list1.Bounds.Height) Write("Item 40 in viewport");
        });
        menuOpen.Click += (_, _) => Write("menu menuOpen");
        link1.Click += (_, _) => Write("click link1");
        tbAuto.TextChanged += (_, _) => popup1.IsOpen = true;
        popupList.SelectionChanged += (_, _) =>
        {
            Write($"popup {((ListBoxItem)popupList.SelectedItem!).Content}");
            popup1.IsOpen = false;
        };

        btnTitle.Click += (_, _) => { Title = "contract fixture 2"; Write("title"); };
        btnChild.Click += (_, _) => NewWindow("child window").Show(this);
        btnModal.Click += async (_, _) => { await NewWindow("child dialog").ShowDialog(this); Write("modal closed"); };
        btnTopLevel.Click += (_, _) => NewWindow("top-level window").Show();

        Activated += (_, _) => Write("activated");
        OnChange(this, WindowStateProperty, () => Write($"state {WindowState}"));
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
        Opened += (_, _) => { Write("ready"); timer.Start(); };
    }

    static void OnChange(AvaloniaObject target, AvaloniaProperty property, Action action) =>
        target.PropertyChanged += (_, e) => { if (e.Property == property) action(); };

    static Window NewWindow(string title)
    {
        var button = new Button { Content = "done" };
        var window = new Window
        {
            Title = title, Width = 300, Height = 150,
            Content = new StackPanel { Children = { button } },
        };
        button.Click += (_, _) => { Write("click done"); window.Close(); };
        window.AddHandler(KeyDownEvent, (_, e) =>
        {
            if (e.Key != Key.Enter || e.KeyModifiers != (KeyModifiers.Control | KeyModifiers.Shift)) return;
            Write("hotkey ctrl+shift+enter");
            window.Close();
        }, RoutingStrategies.Tunnel);
        return window;
    }
}
