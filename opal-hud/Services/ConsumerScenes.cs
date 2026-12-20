using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;
using FontFamily = System.Windows.Media.FontFamily;
using HorizontalAlignment = System.Windows.HorizontalAlignment;
using Image = System.Windows.Controls.Image;
using Orientation = System.Windows.Controls.Orientation;
using Path = System.IO.Path;
using Point = System.Windows.Point;
using Size = System.Windows.Size;

namespace Opal.Services;

/// <summary>
/// Offscreen native .NET 10 WPF Windows 11 consumer workflow scene renderer (30 fps, crisp 1000x1300).
/// Uses the real SetupWizardWindow XAML and authentic Windows 11 Fluent dark UI (never macOS chrome)
/// without touching the user's active screen or mouse cursor.
/// </summary>
public static class ConsumerScenes
{
    private const int W = 1000;
    private const int H = 1300;
    private static readonly FontFamily UiFont = new("Segoe UI Variable Display, Segoe UI");
    private static readonly FontFamily MonoFont = new("Cascadia Mono, Consolas");

    public static void RenderAll(string baseDir, string wallpaperPath)
    {
        var bg = LoadBackdrop(wallpaperPath);
        RenderWizardScene(Path.Combine(baseDir, "wiz"), bg);
        RenderDownloadsScene(Path.Combine(baseDir, "dl"), bg);
        RenderInvoicesScene(Path.Combine(baseDir, "inv"), bg);
        RenderStudyAndSettingsScene(Path.Combine(baseDir, "stu"), bg);
    }

    private static BitmapSource LoadBackdrop(string wallpaperPath)
    {
        var src = new BitmapImage();
        src.BeginInit();
        src.UriSource = new Uri(Path.GetFullPath(wallpaperPath));
        src.CacheOption = BitmapCacheOption.OnLoad;
        src.EndInit();
        src.Freeze();

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            double s = Math.Max(W / src.Width, H / src.Height);
            double dw = src.Width * s, dh = src.Height * s;
            dc.DrawImage(src, new Rect((W - dw) * 0.5, (H - dh) * 0.5, dw, dh));
            dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(65, 0, 0, 0)), null, new Rect(0, 0, W, H));
        }
        var rtb = new RenderTargetBitmap(W, H, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    private static Border MakeOpalTopPill(string status, bool activeVoice, double t)
    {
        var pill = new Border
        {
            Height = 46,
            CornerRadius = new CornerRadius(23),
            Background = new SolidColorBrush(Color.FromArgb(232, 10, 12, 18)),
            BorderBrush = new SolidColorBrush(Color.FromArgb(72, 255, 255, 255)),
            BorderThickness = new Thickness(1.25),
            Padding = new Thickness(18, 0, 16, 0),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 26, 0, 0),
            Effect = new DropShadowEffect { BlurRadius = 24, ShadowDepth = 6, Opacity = 0.65, Color = Colors.Black }
        };
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        if (activeVoice)
        {
            var wave = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 12, 0) };
            for (int i = 0; i < 4; i++)
            {
                double bh = 7 + 11 * (0.5 + 0.5 * Math.Sin(t * 9.5 + i * 1.3));
                wave.Children.Add(new Border
                {
                    Width = 3.2,
                    Height = bh,
                    CornerRadius = new CornerRadius(1.6),
                    Background = Brushes.White,
                    Margin = new Thickness(1.5, 0, 1.5, 0),
                    VerticalAlignment = VerticalAlignment.Center
                });
            }
            row.Children.Add(wave);
        }
        else
        {
            row.Children.Add(new Ellipse { Width = 9, Height = 9, Fill = new SolidColorBrush(Color.FromRgb(48, 209, 88)), Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center });
        }

        row.Children.Add(new TextBlock
        {
            Text = status,
            Foreground = Brushes.White,
            FontFamily = UiFont,
            FontSize = 15,
            FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center
        });
        pill.Child = row;
        return pill;
    }

    private static Border MakeWin11Window(string title, double width, double height, UIElement body)
    {
        var win = new Border
        {
            Width = width,
            Height = height,
            CornerRadius = new CornerRadius(14),
            Background = new SolidColorBrush(Color.FromRgb(18, 20, 27)),
            BorderBrush = new SolidColorBrush(Color.FromArgb(52, 255, 255, 255)),
            BorderThickness = new Thickness(1),
            ClipToBounds = true,
            Effect = new DropShadowEffect { BlurRadius = 36, ShadowDepth = 14, Opacity = 0.72, Color = Colors.Black }
        };

        var grid = new Grid();
        grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(42) });
        grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        var titleBar = new Border
        {
            Background = new SolidColorBrush(Color.FromRgb(13, 15, 20)),
            BorderBrush = new SolidColorBrush(Color.FromArgb(26, 255, 255, 255)),
            BorderThickness = new Thickness(0, 0, 0, 1),
            Padding = new Thickness(16, 0, 14, 0)
        };
        var tbGrid = new Grid();
        tbGrid.Children.Add(new TextBlock
        {
            Text = title,
            Foreground = new SolidColorBrush(Color.FromRgb(220, 222, 230)),
            FontFamily = UiFont,
            FontSize = 13,
            FontWeight = FontWeights.Medium,
            VerticalAlignment = VerticalAlignment.Center
        });
        // Genuine Windows 11 caption glyphs (—  □  ✕), NEVER macOS traffic lights!
        var caps = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        foreach (var g in new[] { "—", "□", "✕" })
        {
            caps.Children.Add(new TextBlock
            {
                Text = g,
                Foreground = new SolidColorBrush(Color.FromRgb(140, 144, 156)),
                FontFamily = UiFont,
                FontSize = 12,
                Margin = new Thickness(14, 0, 4, 0)
            });
        }
        tbGrid.Children.Add(caps);
        titleBar.Child = tbGrid;

        Grid.SetRow(titleBar, 0);
        Grid.SetRow(body, 1);
        grid.Children.Add(titleBar);
        grid.Children.Add(body);
        win.Child = grid;
        return win;
    }

    private static void SaveFrame(UIElement root, string dir, string prefix, int f)
    {
        root.Measure(new Size(W, H));
        root.Arrange(new Rect(0, 0, W, H));
        root.UpdateLayout();
        var rtb = new RenderTargetBitmap(W, H, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(root);
        var enc = new JpegBitmapEncoder { QualityLevel = 94 };
        enc.Frames.Add(BitmapFrame.Create(rtb));
        using var fs = File.Create(Path.Combine(dir, $"{prefix}_{f:D4}.jpg"));
        enc.Save(fs);
    }

    // 1. Real SetupWizardWindow Onboarding Popup Sequence (8.0s @ 30fps = 240 frames)
    private static void RenderWizardScene(string outDir, BitmapSource bg)
    {
        Directory.CreateDirectory(outDir);
        var wiz = new SetupWizardWindow();
        var card = (FrameworkElement)wiz.Content;
        wiz.Content = null;
        card.Width = 620;
        card.Height = 710;
        card.HorizontalAlignment = HorizontalAlignment.Center;
        card.VerticalAlignment = VerticalAlignment.Center;
        card.RenderTransformOrigin = new Point(0.5, 0.5);

        for (int f = 0; f < 240; f++)
        {
            double t = f / 30.0;
            var canvas = new Grid { Width = W, Height = H };
            canvas.Children.Add(new Image { Source = bg, Width = W, Height = H, Stretch = Stretch.Fill });

            if (t < 6.4)
            {
                if (t < 2.1)
                    wiz.SetDemoState(true, "", "Step 1 · Choose Free Mode or Instant Voice");
                else if (t < 4.3)
                    wiz.SetDemoState(false, "", "✓ $0.00 Free Local Mode selected — zero API costs");
                else
                    wiz.SetDemoState(true, "AIzaSy••••••••••••••••9K2Q", "✓ Ready! Click Finish & Start Opal");

                double pop = Math.Min(1.0, t / 0.35);
                double fadeOut = t > 5.9 ? Math.Max(0.0, 1.0 - (t - 5.9) / 0.5) : 1.0;
                card.Opacity = pop * fadeOut;
                card.RenderTransform = new ScaleTransform(1.06 + 0.08 * pop, 1.06 + 0.08 * pop);
                canvas.Children.Add(card);
            }

            if (t >= 5.7)
            {
                double slide = Math.Min(1.0, (t - 5.7) / 0.45);
                var pill = MakeOpalTopPill("Opal ready  ·  Tap rear mouse button to speak", false, t);
                pill.Margin = new Thickness(0, -40 + 76 * slide, 0, 0);
                pill.Opacity = slide;
                canvas.Children.Add(pill);
            }

            SaveFrame(canvas, outDir, "w", f);
            canvas.Children.Clear();
        }
    }

    // 2. Messy Downloads (214 files) -> Clean Organized Folders in Windows 11 Explorer (8.0s @ 30fps = 240 frames)
    private static void RenderDownloadsScene(string outDir, BitmapSource bg)
    {
        Directory.CreateDirectory(outDir);
        string[] messy =
        {
            "invoice_internet_dec.pdf", "IMG_4821_screenshot.png", "Bio101_Lecture07.pdf", "receipt_train_pass.pdf",
            "Screenshot_2026_12_19.png", "project_backup_v4.zip", "electricity_bill_Q4.pdf", "DSC_0924_trip.jpg",
            "History_Essay_Final2.docx", "old_installer_pack.zip", "Spotify_Receipt_12.pdf", "Math_Formula_Sheet.pdf"
        };
        (string name, string count, Color col)[] folders =
        {
            ("Invoices & Receipts", "42 items · Sorted by month", Color.FromRgb(48, 209, 88)),
            ("Photos & Screenshots", "79 items · PNG & JPG", Color.FromRgb(100, 210, 255)),
            ("School & Study Docs", "68 items · PDF & DOCX", Color.FromRgb(255, 214, 10)),
            ("ZIPs & Archives", "25 items · Compressed", Color.FromRgb(191, 90, 242))
        };

        for (int f = 0; f < 240; f++)
        {
            double t = f / 30.0;
            double progress = Math.Clamp((t - 1.2) / 4.6, 0.0, 1.0);
            int remaining = (int)Math.Round(214 * (1.0 - progress));

            var canvas = new Grid { Width = W, Height = H };
            canvas.Children.Add(new Image { Source = bg, Width = W, Height = H, Stretch = Stretch.Fill });

            string pillTxt = progress < 0.98
                ? $"Opal · Organizing Downloads ({214 - remaining}/214 sorted)"
                : "Opal · Done — 214 files sorted into 4 folders";
            canvas.Children.Add(MakeOpalTopPill(pillTxt, progress < 0.98, t));

            var body = new StackPanel { Margin = new Thickness(26, 22, 26, 22) };
            // Explorer address & counter bar
            var addr = new Border
            {
                Background = new SolidColorBrush(Color.FromRgb(26, 29, 38)),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(16, 11, 16, 11),
                Margin = new Thickness(0, 0, 0, 20)
            };
            var addrGrid = new Grid();
            addrGrid.Children.Add(new TextBlock
            {
                Text = "This PC   ›   Downloads",
                Foreground = new SolidColorBrush(Color.FromRgb(210, 214, 224)),
                FontFamily = UiFont,
                FontSize = 14.5,
                FontWeight = FontWeights.Medium
            });
            addrGrid.Children.Add(new TextBlock
            {
                Text = remaining > 0 ? $"{remaining} unsorted files" : "✓ 0 clutter left",
                Foreground = new SolidColorBrush(remaining > 0 ? Color.FromRgb(255, 159, 10) : Color.FromRgb(48, 209, 88)),
                FontFamily = MonoFont,
                FontSize = 13.5,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Right
            });
            addr.Child = addrGrid;
            body.Children.Add(addr);

            // Clean destination folders growing live
            var folderGrid = new UniformGrid { Columns = 2, Margin = new Thickness(0, 0, 0, 18) };
            for (int i = 0; i < 4; i++)
            {
                double fp = Math.Clamp((progress - i * 0.14) / 0.45, 0.0, 1.0);
                var fc = new Border
                {
                    Background = new SolidColorBrush(Color.FromRgb(25, 28, 37)),
                    BorderBrush = new SolidColorBrush(Color.FromArgb((byte)(40 + 130 * fp), folders[i].col.R, folders[i].col.G, folders[i].col.B)),
                    BorderThickness = new Thickness(1.2),
                    CornerRadius = new CornerRadius(14),
                    Padding = new Thickness(18, 16, 18, 16),
                    Margin = new Thickness(6),
                    Opacity = 0.35 + 0.65 * fp
                };
                var sp = new StackPanel();
                var topRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 6) };
                topRow.Children.Add(new Border
                {
                    Width = 18, Height = 14, CornerRadius = new CornerRadius(3),
                    Background = new SolidColorBrush(folders[i].col),
                    Margin = new Thickness(0, 0, 10, 0)
                });
                topRow.Children.Add(new TextBlock
                {
                    Text = folders[i].name,
                    Foreground = Brushes.White,
                    FontFamily = UiFont,
                    FontSize = 15.5,
                    FontWeight = FontWeights.SemiBold
                });
                sp.Children.Add(topRow);
                sp.Children.Add(new TextBlock
                {
                    Text = fp > 0.1 ? folders[i].count : "Creating folder...",
                    Foreground = new SolidColorBrush(Color.FromRgb(152, 156, 168)),
                    FontFamily = UiFont,
                    FontSize = 13
                });
                fc.Child = sp;
                folderGrid.Children.Add(fc);
            }
            body.Children.Add(folderGrid);

            // Remaining messy files list shrinking cleanly as they get swept into folders
            int visibleMessy = (int)Math.Ceiling(messy.Length * (1.0 - progress));
            for (int m = 0; m < visibleMessy; m++)
            {
                var row = new Border
                {
                    Background = new SolidColorBrush(Color.FromRgb(23, 25, 33)),
                    CornerRadius = new CornerRadius(8),
                    Padding = new Thickness(14, 9, 14, 9),
                    Margin = new Thickness(4, 3, 4, 3)
                };
                var rg = new Grid();
                rg.Children.Add(new TextBlock
                {
                    Text = messy[m],
                    Foreground = new SolidColorBrush(Color.FromRgb(198, 202, 212)),
                    FontFamily = MonoFont,
                    FontSize = 13
                });
                rg.Children.Add(new TextBlock
                {
                    Text = m == visibleMessy - 1 ? "Moving →" : "Unsorted",
                    Foreground = new SolidColorBrush(m == visibleMessy - 1 ? Color.FromRgb(100, 210, 255) : Color.FromRgb(120, 124, 136)),
                    FontFamily = UiFont,
                    FontSize = 12.5,
                    HorizontalAlignment = HorizontalAlignment.Right
                });
                row.Child = rg;
                body.Children.Add(row);
            }

            if (visibleMessy == 0)
            {
                body.Children.Add(new Border
                {
                    Background = new SolidColorBrush(Color.FromArgb(28, 48, 209, 88)),
                    BorderBrush = new SolidColorBrush(Color.FromArgb(110, 48, 209, 88)),
                    BorderThickness = new Thickness(1),
                    CornerRadius = new CornerRadius(14),
                    Padding = new Thickness(20, 22, 20, 22),
                    Margin = new Thickness(6, 18, 6, 0),
                    Child = new TextBlock
                    {
                        Text = "✓ All 214 files neatly sorted by category and month in 4.6 seconds.",
                        Foreground = new SolidColorBrush(Color.FromRgb(48, 209, 88)),
                        FontFamily = UiFont,
                        FontSize = 16,
                        FontWeight = FontWeights.SemiBold,
                        HorizontalAlignment = HorizontalAlignment.Center
                    }
                });
            }

            var win = MakeWin11Window("File Explorer — Downloads", 910, 1080, body);
            win.HorizontalAlignment = HorizontalAlignment.Center;
            win.VerticalAlignment = VerticalAlignment.Top;
            win.Margin = new Thickness(0, 104, 0, 0);
            canvas.Children.Add(win);

            SaveFrame(canvas, outDir, "d", f);
        }
    }

    // 3. PDF Invoices -> Budget Spreadsheet Auto-Fill (8.0s @ 30fps = 240 frames)
    private static void RenderInvoicesScene(string outDir, BitmapSource bg)
    {
        Directory.CreateDirectory(outDir);
        (string vendor, string date, string cat, double amt)[] bills =
        {
            ("Swisscom Fiber Home", "2026-12-03", "Internet", 69.00),
            ("SBB Commuter Rail Pass", "2026-12-06", "Transport", 85.00),
            ("City Power & Utilities", "2026-12-11", "Home", 142.50),
            ("Health Insurance Dec", "2026-12-15", "Health", 318.40),
            ("Cloud Photo Backup", "2026-12-18", "Digital", 9.90)
        };

        for (int f = 0; f < 240; f++)
        {
            double t = f / 30.0;
            int filled = Math.Clamp((int)Math.Floor((t - 0.8) / 1.05), 0, bills.Length);
            double runningTotal = 0;
            for (int i = 0; i < filled; i++) runningTotal += bills[i].amt;

            var canvas = new Grid { Width = W, Height = H };
            canvas.Children.Add(new Image { Source = bg, Width = W, Height = H, Stretch = Stretch.Fill });

            string status = filled < bills.Length
                ? $"Opal · Extracting PDF bill {Math.Min(bills.Length, filled + 1)}/5 into Budget"
                : "Opal · All 5 bills entered · Total CHF 624.80 verified";
            canvas.Children.Add(MakeOpalTopPill(status, filled < bills.Length, t));

            var stack = new StackPanel { Margin = new Thickness(44, 102, 44, 0) };

            // Top Window: Open PDF Invoice Viewer
            int activeIdx = Math.Min(bills.Length - 1, Math.Max(0, filled));
            var curBill = bills[activeIdx];
            var pdfBody = new Grid { Margin = new Thickness(24, 18, 24, 18) };
            var pdfCard = new Border
            {
                Background = new SolidColorBrush(Color.FromRgb(244, 245, 248)),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(24, 20, 24, 20)
            };
            var pdfSp = new StackPanel();
            pdfSp.Children.Add(new TextBlock { Text = $"INVOICE PDF  ·  #{202610 + activeIdx}", Foreground = new SolidColorBrush(Color.FromRgb(110, 114, 126)), FontFamily = MonoFont, FontSize = 12.5, FontWeight = FontWeights.SemiBold });
            pdfSp.Children.Add(new TextBlock { Text = curBill.vendor, Foreground = new SolidColorBrush(Color.FromRgb(16, 18, 24)), FontFamily = UiFont, FontSize = 24, FontWeight = FontWeights.Bold, Margin = new Thickness(0, 6, 0, 4) });
            pdfSp.Children.Add(new TextBlock { Text = $"Billing Date: {curBill.date}   ·   Category: {curBill.cat}", Foreground = new SolidColorBrush(Color.FromRgb(80, 84, 96)), FontFamily = UiFont, FontSize = 14 });
            var amtBadge = new Border
            {
                Background = new SolidColorBrush(Color.FromArgb(35, 48, 209, 88)),
                BorderBrush = new SolidColorBrush(Color.FromRgb(30, 150, 68)),
                BorderThickness = new Thickness(1.5),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(14, 8, 14, 8),
                Margin = new Thickness(0, 14, 0, 0),
                HorizontalAlignment = HorizontalAlignment.Left,
                Child = new TextBlock { Text = $"Amount Due:  CHF {curBill.amt:F2}", Foreground = new SolidColorBrush(Color.FromRgb(18, 118, 48)), FontFamily = MonoFont, FontSize = 17, FontWeight = FontWeights.Bold }
            };
            pdfSp.Children.Add(amtBadge);
            pdfCard.Child = pdfSp;
            pdfBody.Children.Add(pdfCard);
            stack.Children.Add(MakeWin11Window($"PDF Viewer — {curBill.vendor.Replace(' ', '_')}.pdf", 912, 276, pdfBody));

            // Bottom Window: Monthly Budget Table auto-populating
            var sheetBody = new StackPanel { Margin = new Thickness(22, 18, 22, 18) };
            var hdr = new Grid { Margin = new Thickness(10, 0, 10, 10) };
            hdr.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2.2, GridUnitType.Star) });
            hdr.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.1, GridUnitType.Star) });
            hdr.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.0, GridUnitType.Star) });
            hdr.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.1, GridUnitType.Star) });
            string[] cols = { "VENDOR", "DATE", "TAG", "AMOUNT" };
            for (int c = 0; c < 4; c++)
            {
                var tb = new TextBlock { Text = cols[c], Foreground = new SolidColorBrush(Color.FromRgb(130, 136, 150)), FontFamily = MonoFont, FontSize = 12, FontWeight = FontWeights.SemiBold };
                if (c == 3) tb.HorizontalAlignment = HorizontalAlignment.Right;
                Grid.SetColumn(tb, c);
                hdr.Children.Add(tb);
            }
            sheetBody.Children.Add(hdr);

            for (int r = 0; r < bills.Length; r++)
            {
                bool isFilled = r < filled;
                bool isJustAdded = r == filled - 1;
                var rowB = new Border
                {
                    Background = new SolidColorBrush(isJustAdded ? Color.FromArgb(44, 48, 209, 88) : Color.FromRgb(25, 28, 37)),
                    BorderBrush = new SolidColorBrush(isJustAdded ? Color.FromRgb(48, 209, 88) : Color.FromArgb(24, 255, 255, 255)),
                    BorderThickness = new Thickness(1),
                    CornerRadius = new CornerRadius(9),
                    Padding = new Thickness(14, 12, 14, 12),
                    Margin = new Thickness(0, 4, 0, 4),
                    Opacity = isFilled ? 1.0 : 0.32
                };
                var rg = new Grid();
                rg.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2.2, GridUnitType.Star) });
                rg.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.1, GridUnitType.Star) });
                rg.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.0, GridUnitType.Star) });
                rg.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.1, GridUnitType.Star) });

                string[] vals = isFilled
                    ? new[] { bills[r].vendor, bills[r].date, bills[r].cat, $"CHF {bills[r].amt:F2}" }
                    : new[] { "Waiting for Opal...", "—", "—", "—" };
                for (int c = 0; c < 4; c++)
                {
                    var tb = new TextBlock
                    {
                        Text = vals[c],
                        Foreground = c == 3 && isFilled ? new SolidColorBrush(Color.FromRgb(48, 209, 88)) : Brushes.White,
                        FontFamily = c == 3 || c == 1 ? MonoFont : UiFont,
                        FontSize = 14,
                        FontWeight = c == 0 || c == 3 ? FontWeights.SemiBold : FontWeights.Normal
                    };
                    if (c == 3) tb.HorizontalAlignment = HorizontalAlignment.Right;
                    Grid.SetColumn(tb, c);
                    rg.Children.Add(tb);
                }
                rowB.Child = rg;
                sheetBody.Children.Add(rowB);
            }

            // Total Summary Bar
            var totBar = new Border
            {
                Background = new SolidColorBrush(Color.FromRgb(14, 17, 23)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(60, 255, 255, 255)),
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(18, 16, 18, 16),
                Margin = new Thickness(0, 14, 0, 0)
            };
            var tg = new Grid();
            tg.Children.Add(new TextBlock { Text = "MONTHLY TOTAL (AUTO-SUMMED)", Foreground = new SolidColorBrush(Color.FromRgb(160, 165, 178)), FontFamily = MonoFont, FontSize = 13, VerticalAlignment = VerticalAlignment.Center });
            tg.Children.Add(new TextBlock { Text = $"CHF {runningTotal:F2}", Foreground = Brushes.White, FontFamily = MonoFont, FontSize = 22, FontWeight = FontWeights.Bold, HorizontalAlignment = HorizontalAlignment.Right });
            totBar.Child = tg;
            sheetBody.Children.Add(totBar);

            var sheetWin = MakeWin11Window("Household_Budget_2026.xlsx — December", 912, 492, sheetBody);
            sheetWin.Margin = new Thickness(0, 18, 0, 0);
            stack.Children.Add(sheetWin);

            canvas.Children.Add(stack);
            SaveFrame(canvas, outDir, "i", f);
        }
    }

    // 4. Lecture Slide -> Study Notes (0..4.5s) & Windows 11 Quick Settings by Voice (4.5..9.0s) (270 frames)
    private static void RenderStudyAndSettingsScene(string outDir, BitmapSource bg)
    {
        Directory.CreateDirectory(outDir);
        for (int f = 0; f < 270; f++)
        {
            double t = f / 30.0;
            var canvas = new Grid { Width = W, Height = H };
            canvas.Children.Add(new Image { Source = bg, Width = W, Height = H, Stretch = Stretch.Fill });

            if (t < 4.5)
            {
                bool snapped = t >= 1.6;
                canvas.Children.Add(MakeOpalTopPill(snapped ? "Opal · Captured slide (147 ms) & summarized notes" : "Opal · Reading Lecture_07.pdf...", !snapped, t));

                var stack = new StackPanel { Margin = new Thickness(44, 104, 44, 0) };
                var slideCard = new Border
                {
                    Background = new SolidColorBrush(Color.FromRgb(245, 246, 250)),
                    CornerRadius = new CornerRadius(10),
                    Padding = new Thickness(24, 20, 24, 20),
                    Margin = new Thickness(20)
                };
                var sp = new StackPanel();
                sp.Children.Add(new TextBlock { Text = "BIOLOGY 101 · SLIDE 34 / 82", Foreground = new SolidColorBrush(Color.FromRgb(95, 100, 115)), FontFamily = MonoFont, FontSize = 12, FontWeight = FontWeights.SemiBold });
                sp.Children.Add(new TextBlock { Text = "Mitochondrial ATP Synthesis & Proton Gradient", Foreground = new SolidColorBrush(Color.FromRgb(18, 20, 28)), FontFamily = UiFont, FontSize = 21, FontWeight = FontWeights.Bold, Margin = new Thickness(0, 6, 0, 8) });
                sp.Children.Add(new TextBlock { Text = "H+ ions flow across the inner membrane through ATP synthase, converting ADP + Pi into 32–34 ATP molecules per glucose cycle.", Foreground = new SolidColorBrush(Color.FromRgb(65, 70, 84)), FontFamily = UiFont, FontSize = 14.5, TextWrapping = TextWrapping.Wrap });
                slideCard.Child = sp;
                stack.Children.Add(MakeWin11Window("Lecture_07_Bioenergetics.pdf", 912, 260, slideCard));

                var notesSp = new StackPanel { Margin = new Thickness(26, 22, 26, 22) };
                notesSp.Children.Add(new TextBlock { Text = "# Exam Summary — Cellular Respiration", Foreground = Brushes.White, FontFamily = UiFont, FontSize = 20, FontWeight = FontWeights.Bold, Margin = new Thickness(0, 0, 0, 14) });
                if (snapped)
                {
                    double np = Math.Clamp((t - 1.6) / 0.5, 0.0, 1.0);
                    notesSp.Children.Add(new Border
                    {
                        Background = new SolidColorBrush(Color.FromArgb(30, 100, 210, 255)),
                        BorderBrush = new SolidColorBrush(Color.FromArgb(120, 100, 210, 255)),
                        BorderThickness = new Thickness(1),
                        CornerRadius = new CornerRadius(10),
                        Padding = new Thickness(16, 12, 16, 12),
                        Margin = new Thickness(0, 0, 0, 16),
                        Opacity = np,
                        Child = new TextBlock { Text = "✓ Pasted clean 147 ms DWM diagram from Clipboard (0% HUD overlap)", Foreground = new SolidColorBrush(Color.FromRgb(120, 215, 255)), FontFamily = MonoFont, FontSize = 13 }
                    });
                    string[] bullets =
                    {
                        "• Driver: Proton motive force (H+ gradient across inner membrane)",
                        "• Enzyme: ATP Synthase rotary complex (ADP + Pi → ATP)",
                        "• Net Yield: ~32–34 ATP per glucose molecule (Exam key figure)"
                    };
                    for (int b = 0; b < bullets.Length; b++)
                    {
                        double bp = Math.Clamp((t - (2.0 + b * 0.45)) / 0.35, 0.0, 1.0);
                        notesSp.Children.Add(new TextBlock
                        {
                            Text = bullets[b],
                            Foreground = new SolidColorBrush(Color.FromRgb(222, 226, 236)),
                            FontFamily = UiFont,
                            FontSize = 15.5,
                            Margin = new Thickness(0, 7, 0, 7),
                            Opacity = bp,
                            TextWrapping = TextWrapping.Wrap
                        });
                    }
                }
                var notesWin = MakeWin11Window("Study_Notes_Biology.md", 912, 460, notesSp);
                notesWin.Margin = new Thickness(0, 18, 0, 0);
                stack.Children.Add(notesWin);
                canvas.Children.Add(stack);
            }
            else
            {
                // Windows 11 Quick Settings toggling live by voice!
                double st = t - 4.5;
                canvas.Children.Add(MakeOpalTopPill("Opal · Updating Night Light, Headphones & Focus", st < 3.2, t));

                var cardBody = new StackPanel { Margin = new Thickness(32, 28, 32, 28) };
                cardBody.Children.Add(new TextBlock { Text = "Windows 11 Quick Controls", Foreground = new SolidColorBrush(Color.FromRgb(160, 165, 178)), FontFamily = UiFont, FontSize = 14, Margin = new Thickness(0, 0, 0, 18) });

                (string title, string sub, double onAt)[] toggles =
                {
                    ("Night Light", "Warm display · 4200K eye comfort", 0.7),
                    ("Audio Output", "Switched to Sony WH-1000XM5 Headphones", 1.6),
                    ("Do Not Disturb", "Notifications muted for 60 minutes", 2.4)
                };

                foreach (var tg in toggles)
                {
                    bool isOn = st >= tg.onAt;
                    var tile = new Border
                    {
                        Background = new SolidColorBrush(isOn ? Color.FromArgb(44, 76, 194, 255) : Color.FromRgb(26, 29, 38)),
                        BorderBrush = new SolidColorBrush(isOn ? Color.FromRgb(76, 194, 255) : Color.FromArgb(35, 255, 255, 255)),
                        BorderThickness = new Thickness(1.5),
                        CornerRadius = new CornerRadius(16),
                        Padding = new Thickness(24, 22, 24, 22),
                        Margin = new Thickness(0, 0, 0, 16)
                    };
                    var g = new Grid();
                    var sp = new StackPanel();
                    sp.Children.Add(new TextBlock { Text = tg.title, Foreground = Brushes.White, FontFamily = UiFont, FontSize = 19, FontWeight = FontWeights.SemiBold });
                    sp.Children.Add(new TextBlock { Text = isOn ? tg.sub : "Currently Off", Foreground = new SolidColorBrush(isOn ? Color.FromRgb(185, 230, 255) : Color.FromRgb(130, 134, 148)), FontFamily = UiFont, FontSize = 14, Margin = new Thickness(0, 4, 0, 0) });
                    g.Children.Add(sp);

                    var pillSwitch = new Border
                    {
                        Width = 58, Height = 32, CornerRadius = new CornerRadius(16),
                        Background = new SolidColorBrush(isOn ? Color.FromRgb(76, 194, 255) : Color.FromRgb(52, 56, 68)),
                        HorizontalAlignment = HorizontalAlignment.Right,
                        VerticalAlignment = VerticalAlignment.Center,
                        Padding = new Thickness(4),
                        Child = new Ellipse
                        {
                            Width = 24, Height = 24,
                            Fill = isOn ? new SolidColorBrush(Color.FromRgb(10, 14, 22)) : Brushes.White,
                            HorizontalAlignment = isOn ? HorizontalAlignment.Right : HorizontalAlignment.Left
                        }
                    };
                    g.Children.Add(pillSwitch);
                    tile.Child = g;
                    cardBody.Children.Add(tile);
                }

                var qsWin = MakeWin11Window("System Quick Controls — Windows 11", 880, 520, cardBody);
                qsWin.HorizontalAlignment = HorizontalAlignment.Center;
                qsWin.VerticalAlignment = VerticalAlignment.Center;
                canvas.Children.Add(qsWin);
            }

            SaveFrame(canvas, outDir, "u", f);
        }
    }
}
