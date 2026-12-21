using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Windows;
using Microsoft.Win32;

namespace OpalSetup;

public static class Program
{
    private const string AppVersion = "1.4.6";
    private const string UninstallRegPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Opal";

    [STAThread]
    public static int Main(string[] args)
    {
        bool silent = args.Any(a =>
            a.Equals("/S", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("-S", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("--silent", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/SILENT", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/VERYSILENT", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/Q", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/QUIET", StringComparison.OrdinalIgnoreCase));

        bool uninstall = args.Any(a =>
            a.Equals("--uninstall", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/UNINSTALL", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/U", StringComparison.OrdinalIgnoreCase));

        try
        {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string opalDir = Path.Combine(local, "Opal");
            string ddDir = Path.Combine(local, "DeskDive", "bin");
            string startMenuShortcut = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                "Opal.lnk");

            if (uninstall)
            {
                StopProcesses("Opal");
                try { if (File.Exists(startMenuShortcut)) File.Delete(startMenuShortcut); } catch { }
                try { Registry.CurrentUser.DeleteSubKeyTree(UninstallRegPath, throwOnMissingSubKey: false); } catch { }
                try
                {
                    if (Directory.Exists(opalDir))
                        Directory.Delete(opalDir, recursive: true);
                }
                catch { }
                return 0;
            }

            Directory.CreateDirectory(opalDir);
            Directory.CreateDirectory(ddDir);

            // Stop existing Opal HUD instance before upgrading files
            StopProcesses("Opal");

            var asm = Assembly.GetExecutingAssembly();
            string? resName = asm.GetManifestResourceNames()
                .FirstOrDefault(n => n.EndsWith("payload.zip", StringComparison.OrdinalIgnoreCase));
            if (resName is not null)
            {
                string tmpZip = Path.Combine(Path.GetTempPath(), $"opal_payload_{Guid.NewGuid():N}.zip");
                using (var s = asm.GetManifestResourceStream(resName)!)
                using (var fs = File.Create(tmpZip))
                {
                    s.CopyTo(fs);
                }

                string tmpExtract = Path.Combine(Path.GetTempPath(), $"opal_ext_{Guid.NewGuid():N}");
                ZipFile.ExtractToDirectory(tmpZip, tmpExtract, overwriteFiles: true);
                try { File.Delete(tmpZip); } catch { }

                string extOpal = Path.Combine(tmpExtract, "Opal");
                if (Directory.Exists(extOpal))
                {
                    foreach (var file in Directory.GetFiles(extOpal, "*", SearchOption.AllDirectories))
                    {
                        string rel = Path.GetRelativePath(extOpal, file);
                        string dest = Path.Combine(opalDir, rel);
                        Directory.CreateDirectory(Path.GetDirectoryName(dest)!);
                        SafeCopy(file, dest);
                    }
                }

                string extDd = Path.Combine(tmpExtract, "DeskDive", "deskdive.exe");
                if (File.Exists(extDd))
                {
                    SafeCopy(extDd, Path.Combine(ddDir, "deskdive.exe"));
                }

                try { Directory.Delete(tmpExtract, recursive: true); } catch { }
            }

            string opalExe = Path.Combine(opalDir, "Opal.exe");
            string uninstallScript = Path.Combine(opalDir, "uninstall.ps1");
            WriteUninstallScript(uninstallScript, opalDir, startMenuShortcut);
            RegisterUninstallEntry(opalDir, opalExe, uninstallScript);
            CreateStartMenuShortcut(startMenuShortcut, opalExe, opalDir);

            // Launch interactive Setup Wizard only in normal (non-silent) mode
            if (!silent && File.Exists(opalExe))
            {
                Process.Start(new ProcessStartInfo(opalExe, "--setup")
                {
                    WorkingDirectory = opalDir,
                    UseShellExecute = true
                });
            }
            return 0;
        }
        catch (Exception ex)
        {
            if (!silent)
            {
                MessageBox.Show($"Opal installation error:\n{ex.Message}", "Opal Setup", MessageBoxButton.OK, MessageBoxImage.Error);
            }
            return 1;
        }
    }

    private static void StopProcesses(string name)
    {
        foreach (var p in Process.GetProcessesByName(name))
        {
            try
            {
                p.Kill();
                p.WaitForExit(1500);
            }
            catch { }
        }
    }

    private static void SafeCopy(string src, string dest)
    {
        try
        {
            File.Copy(src, dest, overwrite: true);
        }
        catch (IOException)
        {
            // Target binary may be locked by a running MCP session; rename aside before replacing.
            string backup = $"{dest}.old.{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}";
            try
            {
                if (File.Exists(dest))
                    File.Move(dest, backup, overwrite: true);
                File.Copy(src, dest, overwrite: true);
            }
            catch { }
        }
    }

    private static void WriteUninstallScript(string scriptPath, string opalDir, string shortcutPath)
    {
        string ps = $$"""
            $ErrorActionPreference = 'SilentlyContinue'
            Get-Process -Name 'Opal' | Stop-Process -Force
            Start-Sleep -Milliseconds 350
            Remove-Item -LiteralPath '{{shortcutPath.Replace("'", "''")}}' -Force
            Remove-Item -Path 'HKCU:\{{UninstallRegPath}}' -Recurse -Force
            $target = '{{opalDir.Replace("'", "''")}}'
            Start-Process cmd.exe -WindowStyle Hidden -ArgumentList "/c ping 127.0.0.1 -n 2 >nul & rmdir /s /q `"$target`""
            """;
        File.WriteAllText(scriptPath, ps);
    }

    private static void RegisterUninstallEntry(string opalDir, string opalExe, string uninstallScript)
    {
        using var key = Registry.CurrentUser.CreateSubKey(UninstallRegPath);
        if (key is null) return;

        string uninstallCmd = $"powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File \"{uninstallScript}\"";
        key.SetValue("DisplayName", "Opal", RegistryValueKind.String);
        key.SetValue("DisplayVersion", AppVersion, RegistryValueKind.String);
        key.SetValue("Publisher", "Simon Eggert", RegistryValueKind.String);
        key.SetValue("DisplayIcon", opalExe, RegistryValueKind.String);
        key.SetValue("InstallLocation", opalDir, RegistryValueKind.String);
        key.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"), RegistryValueKind.String);
        key.SetValue("URLInfoAbout", "https://opalbridge.ch", RegistryValueKind.String);
        key.SetValue("HelpLink", "https://github.com/simoneggert16-png/opal", RegistryValueKind.String);
        key.SetValue("UninstallString", uninstallCmd, RegistryValueKind.String);
        key.SetValue("QuietUninstallString", uninstallCmd, RegistryValueKind.String);
        key.SetValue("NoModify", 1, RegistryValueKind.DWord);
        key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
        key.SetValue("EstimatedSize", 165000, RegistryValueKind.DWord);
    }

    private static void CreateStartMenuShortcut(string shortcutPath, string targetExe, string workDir)
    {
        try
        {
            Type? shellType = Type.GetTypeFromProgID("WScript.Shell");
            if (shellType is null) return;
            dynamic? shell = Activator.CreateInstance(shellType);
            if (shell is null) return;
            dynamic shortcut = shell.CreateShortcut(shortcutPath);
            shortcut.TargetPath = targetExe;
            shortcut.WorkingDirectory = workDir;
            shortcut.IconLocation = $"{targetExe},0";
            shortcut.Description = "Opal — Open-Source Liquid Glass Dynamic Island for Windows 11";
            shortcut.Save();
        }
        catch { }
    }
}
