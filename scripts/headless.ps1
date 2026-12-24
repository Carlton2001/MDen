# Runs a command on a separate Win32 desktop, so that no window opens on the user's desktop.
# Example: scripts/headless.ps1 cargo test -p mden-ui -- --ignored
# The scratch configuration folders are kept in target/headless.
# Windows draws no frames while the display is off, as in standby: animations then stay still.
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;

public static class MdenDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInformation { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr attributes);
    [DllImport("user32.dll", SetLastError = true)]
    static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcessW(string application, StringBuilder commandLine, IntPtr processAttributes,
        IntPtr threadAttributes, bool inheritHandles, int flags, IntPtr environment, string directory,
        ref StartupInfo startup, out ProcessInformation information);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetExitCodeProcess(IntPtr process, out int code);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr handle);

    const uint GenericAll = 0x10000000;
    const int CreateNoWindow = 0x08000000, UseStdHandles = 0x100;

    // Runs the command line on a new desktop and forwards its output to this process.
    public static int Run(string desktopName, string commandLine, string directory) {
        IntPtr desktop = CreateDesktopW(desktopName, IntPtr.Zero, IntPtr.Zero, 0, GenericAll, IntPtr.Zero);
        if (desktop == IntPtr.Zero) throw new Win32Exception();
        try {
            using (var pipe = new AnonymousPipeServerStream(PipeDirection.In, HandleInheritability.Inheritable)) {
                var startup = new StartupInfo();
                startup.cb = Marshal.SizeOf(typeof(StartupInfo));
                startup.lpDesktop = desktopName;
                startup.dwFlags = UseStdHandles;
                IntPtr output = pipe.ClientSafePipeHandle.DangerousGetHandle();
                startup.hStdOutput = output;
                startup.hStdError = output;
                ProcessInformation information;
                if (!CreateProcessW(null, new StringBuilder(commandLine), IntPtr.Zero, IntPtr.Zero, true,
                        CreateNoWindow, IntPtr.Zero, directory, ref startup, out information))
                    throw new Win32Exception();
                // Only the child may hold the write end, so that reading stops when it exits.
                pipe.DisposeLocalCopyOfClientHandle();
                CloseHandle(information.hThread);
                using (var console = Console.OpenStandardOutput()) {
                    pipe.CopyTo(console);
                }
                WaitForSingleObject(information.hProcess, 0xFFFFFFFF);
                int code;
                GetExitCodeProcess(information.hProcess, out code);
                CloseHandle(information.hProcess);
                return code;
            }
        } finally {
            CloseDesktop(desktop);
        }
    }
}
'@

function Quote([string]$Argument) {
    if ($Argument -and $Argument -notmatch '[\s"]') { return $Argument }
    '"' + ($Argument -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
}

$root = Split-Path -Parent $PSScriptRoot
$scratch = Join-Path $root 'target\headless'
$home_ = Join-Path $scratch 'home'
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $home_
# The child inherits this environment: point the configuration folder at the scratch home.
$env:APPDATA = (New-Item -ItemType Directory -Force (Join-Path $home_ 'Roaming')).FullName

if (-not $args) { throw 'Usage: scripts/headless.ps1 <command> [arguments...]' }
$commandLine = ($args | ForEach-Object { Quote $_ }) -join ' '
$desktop = "mden-headless-$PID"
exit [MdenDesktop]::Run($desktop, $commandLine, (Get-Location).Path)
