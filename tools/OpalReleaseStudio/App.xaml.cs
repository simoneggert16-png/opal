using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace OpalReleaseStudio;

public partial class App : Application
{
    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--render-preview", StringComparison.OrdinalIgnoreCase))
        {
            string outPath = e.Args[1];
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(outPath) ?? ".");
                var win = new MainWindow(previewMode: true);
                win.ShowInTaskbar = false;
                win.Left = -4000;
                win.Top = -4000;
                win.Show();
                win.UpdateLayout();

                int w = (int)Math.Ceiling(win.ActualWidth);
                int h = (int)Math.Ceiling(win.ActualHeight);
                var rtb = new RenderTargetBitmap(w, h, 96, 96, PixelFormats.Pbgra32);
                rtb.Render(win);

                var enc = new PngBitmapEncoder();
                enc.Frames.Add(BitmapFrame.Create(rtb));
                using (var fs = File.Create(outPath))
                {
                    enc.Save(fs);
                }
                win.Close();
                Shutdown(0);
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine(ex);
                Shutdown(1);
            }
            return;
        }

        var main = new MainWindow(previewMode: false);
        MainWindow = main;
        main.Show();
    }
}
