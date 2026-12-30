using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Windows;
using Microsoft.Win32;

namespace OpalSetup;

public static class Program
{
    private const string UninstallRegPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Opal";
    private const string RunRegPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string RunValueName = "Opal";
    private const uint ProcessQueryLimitedInformation = 0x1000;

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, int dwProcessId);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool QueryFullProcessImageNameW(
        IntPtr hProcess,
        uint dwFlags,
        StringBuilder lpExeName,
        ref uint lpdwSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private static string GetAppVersion()
    {
        Version? v = Assembly.GetExecutingAssembly().GetName().Version;
        return v is not null
            ? $"{v.Major}.{v.Minor}.{Math.Max(0, v.Build)}"
            : "2.0.0";
    }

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

        bool relaunch = args.Any(a =>
            a.Equals("--relaunch", StringComparison.OrdinalIgnoreCase) ||
            a.Equals("/RELAUNCH", StringComparison.OrdinalIgnoreCase));

        try
        {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (string.IsNullOrWhiteSpace(local))
            {
                throw new InvalidOperationException("Unable to resolve LocalApplicationData folder.");
            }

            string opalDir = Path.Combine(local, "Opal");
            string ddParentDir = Path.Combine(local, "DeskDive");
            string ddDir = Path.Combine(ddParentDir, "bin");
            string startMenuShortcut = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                "Opal.lnk");

            if (uninstall)
            {
                RunUninstall(local, opalDir, startMenuShortcut);
                return 0;
            }

            string appVersion = GetAppVersion();

            // Validate embedded payload BEFORE mutating user directories or stopping processes
            Assembly asm = Assembly.GetExecutingAssembly();
            string? resName = asm.GetManifestResourceNames()
                .FirstOrDefault(n => n.EndsWith("payload.zip", StringComparison.OrdinalIgnoreCase));
            if (resName is null)
            {
                throw new InvalidOperationException("Embedded payload.zip resource is missing from Opal-Setup.exe.");
            }

            using Stream resStream = asm.GetManifestResourceStream(resName)
                ?? throw new InvalidOperationException("Failed to open embedded payload.zip resource stream.");

            // Reject NTFS reparse points and enforce strict per-user ACLs (CurrentUser + LocalSystem)
            AssertNotReparsePoint(ddParentDir);
            EnsureSafeDirectoryWithStrictAcl(opalDir);
            EnsureSafeDirectoryWithStrictAcl(ddDir);

            string opalExe = Path.Combine(opalDir, "Opal.exe");
            string ddExe = Path.Combine(ddDir, "deskdive.exe");
            string staleShadowDdExe = Path.Combine(opalDir, "deskdive.exe");

            // Stop ONLY processes running from the target installation paths (never touch unrelated MCP sessions)
            StopProcessesInDirectory("Opal", opalDir);
            StopProcessesMatchingPaths("deskdive", ddExe, staleShadowDdExe);

            bool extractedOpalExe = false;
            bool extractedDeskdive = false;

            using (var archive = new ZipArchive(resStream, ZipArchiveMode.Read, leaveOpen: false))
            {
                string fullOpalRoot = EnsureTrailingSeparator(Path.GetFullPath(opalDir));
                string fullDdRoot = EnsureTrailingSeparator(Path.GetFullPath(ddDir));

                foreach (ZipArchiveEntry entry in archive.Entries)
                {
                    string normalized = entry.FullName.Replace('\\', '/').TrimStart('/');
                    if (string.IsNullOrEmpty(normalized) || normalized.EndsWith('/'))
                    {
                        continue;
                    }

                    if (normalized.StartsWith("Opal/", StringComparison.OrdinalIgnoreCase))
                    {
                        string rel = normalized["Opal/".Length..];
                        if (string.IsNullOrEmpty(rel))
                        {
                            continue;
                        }

                        // Never leave a shadowed deskdive.exe inside %LOCALAPPDATA%\Opal\
                        if (rel.Equals("deskdive.exe", StringComparison.OrdinalIgnoreCase))
                        {
                            if (!extractedDeskdive)
                            {
                                string ddDest = ValidateZipDest(fullDdRoot, "deskdive.exe", entry.FullName);
                                ExtractEntryToDestination(entry, ddDest, fullDdRoot);
                                extractedDeskdive = true;
                            }
                            continue;
                        }

                        string dest = ValidateZipDest(fullOpalRoot, rel, entry.FullName);
                        ExtractEntryToDestination(entry, dest, fullOpalRoot);
                        if (rel.Equals("Opal.exe", StringComparison.OrdinalIgnoreCase))
                        {
                            extractedOpalExe = true;
                        }
                    }
                    else if (normalized.StartsWith("DeskDive/", StringComparison.OrdinalIgnoreCase))
                    {
                        string rel = normalized["DeskDive/".Length..];
                        if (string.IsNullOrEmpty(rel))
                        {
                            continue;
                        }

                        string dest = ValidateZipDest(fullDdRoot, rel, entry.FullName);
                        ExtractEntryToDestination(entry, dest, fullDdRoot);
                        if (rel.Equals("deskdive.exe", StringComparison.OrdinalIgnoreCase))
                        {
                            extractedDeskdive = true;
                        }
                    }
                }
            }

            if (!extractedOpalExe || !File.Exists(opalExe))
            {
                throw new InvalidOperationException("Embedded payload.zip did not contain Opal/Opal.exe.");
            }

            // Ensure no stale %LOCALAPPDATA%\Opal\deskdive.exe shadows %LOCALAPPDATA%\DeskDive\bin\deskdive.exe
            if (extractedDeskdive && File.Exists(staleShadowDdExe))
            {
                AssertNotReparsePoint(staleShadowDdExe);
                RemoveOrRenameStaleFile(staleShadowDdExe);
            }

            // Remove any legacy mutable uninstall.ps1 from older versions
            string legacyUninstallPs1 = Path.Combine(opalDir, "uninstall.ps1");
            if (File.Exists(legacyUninstallPs1))
            {
                AssertNotReparsePoint(legacyUninstallPs1);
                try { File.Delete(legacyUninstallPs1); } catch { }
            }

            // Deploy native C# self-uninstaller (zero mutable .ps1, zero -ExecutionPolicy Bypass)
            string uninstallerExe = Path.Combine(opalDir, "Opal-Uninstall.exe");
            string? selfPath = Environment.ProcessPath;
            if (string.IsNullOrWhiteSpace(selfPath) || !File.Exists(selfPath))
            {
                throw new InvalidOperationException("Unable to locate running Opal-Setup executable to register uninstaller.");
            }

            if (!string.Equals(Path.GetFullPath(selfPath), Path.GetFullPath(uninstallerExe), StringComparison.OrdinalIgnoreCase))
            {
                SafeCopy(selfPath, uninstallerExe);
            }

            RegisterUninstallEntry(opalDir, opalExe, uninstallerExe, ddExe, appVersion);
            CreateStartMenuShortcut(startMenuShortcut, opalExe, opalDir);

            // Launch interactive Setup Wizard in normal mode, or relaunch quietly after in-app auto-update
            if (File.Exists(opalExe))
            {
                if (!silent)
                {
                    Process.Start(new ProcessStartInfo(opalExe, "--setup")
                    {
                        WorkingDirectory = opalDir,
                        UseShellExecute = true
                    });
                }
                else if (relaunch)
                {
                    Process.Start(new ProcessStartInfo(opalExe)
                    {
                        WorkingDirectory = opalDir,
                        UseShellExecute = true
                    });
                }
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

    private static void RunUninstall(string localAppData, string opalDir, string startMenuShortcut)
    {
        if (Directory.Exists(opalDir))
        {
            AssertNotReparsePoint(opalDir);
            StopProcessesInDirectory("Opal", opalDir);
            StopProcessesMatchingPaths("deskdive", Path.Combine(opalDir, "deskdive.exe"));
        }

        try
        {
            if (File.Exists(startMenuShortcut))
            {
                AssertNotReparsePoint(startMenuShortcut);
                File.Delete(startMenuShortcut);
            }
        }
        catch { }

        // Remove autostart Run entry (HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Opal)
        try
        {
            using RegistryKey? runKey = Registry.CurrentUser.OpenSubKey(RunRegPath, writable: true);
            runKey?.DeleteValue(RunValueName, throwOnMissingValue: false);
        }
        catch { }

        // Remove Add/Remove Programs entry
        try
        {
            Registry.CurrentUser.DeleteSubKeyTree(UninstallRegPath, throwOnMissingSubKey: false);
        }
        catch { }

        if (!Directory.Exists(opalDir))
        {
            return;
        }

        AssertNotReparsePoint(opalDir);

        string? selfPath = Environment.ProcessPath;
        string? selfFull = string.IsNullOrWhiteSpace(selfPath) ? null : Path.GetFullPath(selfPath);
        string fullOpalDir = EnsureTrailingSeparator(Path.GetFullPath(opalDir));
        bool runningInsideOpalDir = selfFull is not null &&
            selfFull.StartsWith(fullOpalDir, StringComparison.OrdinalIgnoreCase);

        if (!runningInsideOpalDir)
        {
            try
            {
                Directory.Delete(opalDir, recursive: true);
                return;
            }
            catch { }
        }
        else
        {
            // Clean as much as possible directly in C# before scheduling self-removal of the folder
            TryDeleteContentsExceptSelf(opalDir, selfFull!);
        }

        if (Directory.Exists(opalDir))
        {
            ScheduleDetachedPowerShellCleanup(localAppData, opalDir);
        }
    }

    private static void TryDeleteContentsExceptSelf(string dirPath, string selfFullPath)
    {
        try
        {
            foreach (string file in Directory.GetFiles(dirPath))
            {
                if (string.Equals(Path.GetFullPath(file), selfFullPath, StringComparison.OrdinalIgnoreCase))
                {
                    continue;
                }
                try { File.Delete(file); } catch { }
            }

            foreach (string subDir in Directory.GetDirectories(dirPath))
            {
                try
                {
                    if ((File.GetAttributes(subDir) & FileAttributes.ReparsePoint) == 0)
                    {
                        Directory.Delete(subDir, recursive: true);
                    }
                }
                catch { }
            }
        }
        catch { }
    }

    private static void ScheduleDetachedPowerShellCleanup(string workingDir, string targetDir)
    {
        string psExe = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.System),
            "WindowsPowerShell", "v1.0", "powershell.exe");

        if (!File.Exists(psExe))
        {
            return;
        }

        // Pass targetDir strictly via environment variable — zero string interpolation or cmd.exe /c!
        const string cleanupScript =
            "$p = $env:OPAL_UNINSTALL_TARGET; " +
            "if (-not [string]::IsNullOrWhiteSpace($p)) { " +
            "  Start-Sleep -Milliseconds 900; " +
            "  for ($i = 0; $i -lt 12 -and (Test-Path -LiteralPath $p); $i++) { " +
            "    $it = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue; " +
            "    if ($it -and (($it.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0)) { " +
            "      Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue " +
            "    } else { break }; " +
            "    if (Test-Path -LiteralPath $p) { Start-Sleep -Milliseconds 500 } " +
            "  } " +
            "}";

        var psi = new ProcessStartInfo
        {
            FileName = psExe,
            WorkingDirectory = workingDir,
            UseShellExecute = false,
            CreateNoWindow = true,
            WindowStyle = ProcessWindowStyle.Hidden
        };
        psi.ArgumentList.Add("-NoProfile");
        psi.ArgumentList.Add("-NonInteractive");
        psi.ArgumentList.Add("-WindowStyle");
        psi.ArgumentList.Add("Hidden");
        psi.ArgumentList.Add("-Command");
        psi.ArgumentList.Add(cleanupScript);
        psi.Environment["OPAL_UNINSTALL_TARGET"] = targetDir;

        Process.Start(psi);
    }

    private static string EnsureTrailingSeparator(string path) =>
        path.EndsWith(Path.DirectorySeparatorChar) ? path : path + Path.DirectorySeparatorChar;

    private static void AssertNotReparsePoint(string path)
    {
        if (File.Exists(path) || Directory.Exists(path))
        {
            FileAttributes attrs = File.GetAttributes(path);
            if ((attrs & FileAttributes.ReparsePoint) != 0)
            {
                throw new UnauthorizedAccessException($"Security error: refusing to access NTFS reparse point '{path}'.");
            }
        }
    }

    private static void EnsureSafeDirectoryWithStrictAcl(string dirPath)
    {
        AssertNotReparsePoint(dirPath);
        Directory.CreateDirectory(dirPath);
        AssertNotReparsePoint(dirPath);
        ApplyStrictUserAcl(dirPath);
    }

    private static void ApplyStrictUserAcl(string dirPath)
    {
        var dirInfo = new DirectoryInfo(dirPath);
        var security = new DirectorySecurity();
        security.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);

        using WindowsIdentity identity = WindowsIdentity.GetCurrent();
        SecurityIdentifier currentUser = identity.User
            ?? throw new InvalidOperationException("Unable to determine current Windows user SID.");
        var localSystem = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);

        const InheritanceFlags inherit = InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit;

        security.AddAccessRule(new FileSystemAccessRule(
            currentUser,
            FileSystemRights.FullControl,
            inherit,
            PropagationFlags.None,
            AccessControlType.Allow));

        security.AddAccessRule(new FileSystemAccessRule(
            localSystem,
            FileSystemRights.FullControl,
            inherit,
            PropagationFlags.None,
            AccessControlType.Allow));

        FileSystemAclExtensions.SetAccessControl(dirInfo, security);
    }

    private static void EnsureSafeSubdirectoryChain(string targetDir, string fullRootWithSep)
    {
        string fullTarget = Path.GetFullPath(targetDir);
        string trimmedRoot = fullRootWithSep.TrimEnd(Path.DirectorySeparatorChar);
        if (string.Equals(fullTarget, trimmedRoot, StringComparison.OrdinalIgnoreCase))
        {
            AssertNotReparsePoint(trimmedRoot);
            return;
        }

        if (!fullTarget.StartsWith(fullRootWithSep, StringComparison.OrdinalIgnoreCase))
        {
            throw new InvalidDataException($"Path escapes allowed root directory: '{targetDir}'");
        }

        string rel = fullTarget[fullRootWithSep.Length..];
        string current = trimmedRoot;
        foreach (string part in rel.Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
        {
            current = Path.Combine(current, part);
            AssertNotReparsePoint(current);
            if (!Directory.Exists(current))
            {
                Directory.CreateDirectory(current);
            }
            AssertNotReparsePoint(current);
        }
    }

    private static string ValidateZipDest(string fullRootWithSep, string relativePath, string rawEntryName)
    {
        string dest = Path.GetFullPath(Path.Combine(fullRootWithSep, relativePath.Replace('/', Path.DirectorySeparatorChar)));
        if (!dest.StartsWith(fullRootWithSep, StringComparison.OrdinalIgnoreCase))
        {
            throw new InvalidDataException($"Zip-Slip attempt blocked for archive entry '{rawEntryName}'.");
        }
        return dest;
    }

    private static void ExtractEntryToDestination(ZipArchiveEntry entry, string dest, string fullRootWithSep)
    {
        string parentDir = Path.GetDirectoryName(dest)
            ?? throw new InvalidOperationException($"Unable to determine parent directory for '{dest}'.");
        EnsureSafeSubdirectoryChain(parentDir, fullRootWithSep);
        AssertNotReparsePoint(dest);

        string staged = $"{dest}.new.{Guid.NewGuid():N}";
        try
        {
            using (Stream src = entry.Open())
            using (var dst = new FileStream(staged, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                src.CopyTo(dst);
            }

            SafeReplaceFile(staged, dest);
        }
        finally
        {
            if (File.Exists(staged))
            {
                try { File.Delete(staged); } catch { }
            }
        }
    }

    private static void SafeReplaceFile(string stagedSrc, string dest)
    {
        AssertNotReparsePoint(dest);
        try
        {
            File.Move(stagedSrc, dest, overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Target binary may be transiently locked; rename aside before replacing and propagate any failure.
            string backup = $"{dest}.old.{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}.{Guid.NewGuid():N}";
            if (File.Exists(dest))
            {
                File.Move(dest, backup, overwrite: true);
            }
            File.Move(stagedSrc, dest, overwrite: true);
        }
    }

    private static void SafeCopy(string src, string dest)
    {
        AssertNotReparsePoint(dest);
        try
        {
            File.Copy(src, dest, overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            string backup = $"{dest}.old.{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}.{Guid.NewGuid():N}";
            if (File.Exists(dest))
            {
                File.Move(dest, backup, overwrite: true);
            }
            File.Copy(src, dest, overwrite: true);
        }
    }

    private static void RemoveOrRenameStaleFile(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            string backup = $"{path}.old.{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}.{Guid.NewGuid():N}";
            File.Move(path, backup, overwrite: true);
        }
    }

    private static string? TryGetProcessExecutablePath(Process process)
    {
        try
        {
            return process.MainModule?.FileName;
        }
        catch
        {
            IntPtr handle = OpenProcess(ProcessQueryLimitedInformation, false, process.Id);
            if (handle == IntPtr.Zero)
            {
                return null;
            }
            try
            {
                uint size = 1024;
                var sb = new StringBuilder((int)size);
                return QueryFullProcessImageNameW(handle, 0, sb, ref size)
                    ? sb.ToString()
                    : null;
            }
            finally
            {
                CloseHandle(handle);
            }
        }
    }

    private static void StopProcessesMatchingPaths(string processName, params string[] targetPaths)
    {
        var normalizedTargets = new HashSet<string>(
            targetPaths.Select(Path.GetFullPath),
            StringComparer.OrdinalIgnoreCase);

        int currentPid = Environment.ProcessId;
        foreach (Process p in Process.GetProcessesByName(processName))
        {
            using (p)
            {
                if (p.Id == currentPid)
                {
                    continue;
                }

                string? exePath = TryGetProcessExecutablePath(p);
                if (string.IsNullOrWhiteSpace(exePath))
                {
                    continue;
                }

                if (!normalizedTargets.Contains(Path.GetFullPath(exePath)))
                {
                    continue;
                }

                try
                {
                    p.Kill();
                    p.WaitForExit(3000);
                }
                catch { }
            }
        }
    }

    private static void StopProcessesInDirectory(string processName, string directoryPath)
    {
        string fullDir = EnsureTrailingSeparator(Path.GetFullPath(directoryPath));
        int currentPid = Environment.ProcessId;

        foreach (Process p in Process.GetProcessesByName(processName))
        {
            using (p)
            {
                if (p.Id == currentPid)
                {
                    continue;
                }

                string? exePath = TryGetProcessExecutablePath(p);
                if (string.IsNullOrWhiteSpace(exePath))
                {
                    continue;
                }

                if (!Path.GetFullPath(exePath).StartsWith(fullDir, StringComparison.OrdinalIgnoreCase))
                {
                    continue;
                }

                try
                {
                    p.Kill();
                    p.WaitForExit(3000);
                }
                catch { }
            }
        }
    }

    private static int EstimateInstallSizeKb(string opalDir, string ddExe)
    {
        try
        {
            long bytes = 0;
            if (Directory.Exists(opalDir))
            {
                foreach (string file in Directory.GetFiles(opalDir, "*", SearchOption.AllDirectories))
                {
                    try { bytes += new FileInfo(file).Length; } catch { }
                }
            }
            if (File.Exists(ddExe))
            {
                try { bytes += new FileInfo(ddExe).Length; } catch { }
            }
            if (bytes > 0)
            {
                return (int)Math.Clamp(bytes / 1024L, 1L, int.MaxValue);
            }
        }
        catch { }

        return 165000;
    }

    private static void RegisterUninstallEntry(
        string opalDir,
        string opalExe,
        string uninstallerExe,
        string ddExe,
        string appVersion)
    {
        using RegistryKey? key = Registry.CurrentUser.CreateSubKey(UninstallRegPath);
        if (key is null)
        {
            return;
        }

        string uninstallCmd = $"\"{uninstallerExe}\" --uninstall";
        string quietUninstallCmd = $"\"{uninstallerExe}\" --uninstall --silent";

        key.SetValue("DisplayName", "Opal", RegistryValueKind.String);
        key.SetValue("DisplayVersion", appVersion, RegistryValueKind.String);
        key.SetValue("Publisher", "Simon Eggert", RegistryValueKind.String);
        key.SetValue("DisplayIcon", opalExe, RegistryValueKind.String);
        key.SetValue("InstallLocation", opalDir, RegistryValueKind.String);
        key.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"), RegistryValueKind.String);
        key.SetValue("URLInfoAbout", "https://opalbridge.ch", RegistryValueKind.String);
        key.SetValue("HelpLink", "https://github.com/simoneggert16-png/opal", RegistryValueKind.String);
        key.SetValue("UninstallString", uninstallCmd, RegistryValueKind.String);
        key.SetValue("QuietUninstallString", quietUninstallCmd, RegistryValueKind.String);
        key.SetValue("NoModify", 1, RegistryValueKind.DWord);
        key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
        key.SetValue("EstimatedSize", EstimateInstallSizeKb(opalDir, ddExe), RegistryValueKind.DWord);
    }

    private static void CreateStartMenuShortcut(string shortcutPath, string targetExe, string workDir)
    {
        try
        {
            Type? shellType = Type.GetTypeFromProgID("WScript.Shell");
            if (shellType is null)
            {
                return;
            }
            dynamic? shell = Activator.CreateInstance(shellType);
            if (shell is null)
            {
                return;
            }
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
