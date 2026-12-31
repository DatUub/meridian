# Starts a build's own programs without administrator rights. The bench may have them, because PresentMon needs
# them to record, and a build is a program from anybody. Without administrator rights nothing changes here.
# The build gets a copy of this program's own token in which the Administrators group only counts for refusals,
# with the privileges and the integrity level of a normal program: the same account, in the same session. All that
# it starts itself has the same rights. The flight runner does the same (runner/src/starter/rights.rs).
# This file comes after config.ps1 everywhere: the copy of PresentMon that Start-Bench.ps1 made goes before the kit's.
if ($global:BenchPresentMonCopy) { $BenchPresentMon = $global:BenchPresentMonCopy }
function Test-HasAdmin {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
# Windows PowerShell by its full path: a program of this user can say for a bare name what gets started.
function Get-WindowsPowerShell { Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\powershell.exe' }
function Get-WindowsTool([string]$Name) { Join-Path ([Environment]::SystemDirectory) $Name }
# Commands come from the modules of Windows only, not from the user's own folder, which is the first one otherwise.
function Use-WindowsModules {
    $env:PSModulePath = (@("$PSHOME\Modules", (Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\Modules')) | Select-Object -Unique) -join ';'
}
# Opens the scripts and tools of the kit so that nobody can change, move or replace them until this process ends, and
# tells the SHA-256 of all of them. A build runs as the same user and may write into the kit, and what is started
# from there after it can have administrator rights. Its text is also in the wrapper of Start-Bench.ps1.
$HoldKit = {
    param([string]$Root)
    $sha = [Security.Cryptography.SHA256]::Create()
    $files = @(); $lines = ''
    foreach ($part in '.', 'scripts', 'fair', 'tools') {
        $folder = [IO.Path]::Combine($Root, $part)
        if (-not [IO.Directory]::Exists($folder)) { continue }
        $names = @([IO.Directory]::GetFiles($folder) | Where-Object { [IO.Path]::GetExtension($_) -in '.ps1', '.exe' })
        [Array]::Sort($names, [StringComparer]::OrdinalIgnoreCase)
        foreach ($name in $names) {
            $file = $null
            for ($try = 0; -not $file; $try++) {
                try { $file = [IO.File]::Open($name, 'Open', 'Read', 'Read') } catch { if ($try -ge 20) { throw }; Start-Sleep -Milliseconds 100 }
            }
            $files += $file
            $lines += "$part|$([IO.Path]::GetFileName($name))|$([BitConverter]::ToString($sha.ComputeHash($file)))`n"
        }
    }
    [pscustomobject]@{ Files = $files; Digest = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($lines))) }
}
# A new folder that only administrators can change. Its owner is not the user either, and OW takes from an owner the
# right to change the access. $Owner and $Base are for the tests, which have no administrator rights.
function New-ProtectedFolder([string]$Owner = 'O:BA', [string]$Base = '') {
    if (-not $Base) { $Base = Join-Path ([Environment]::GetFolderPath('Windows')) 'Temp' }
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetSecurityDescriptorSddlForm("$($Owner)D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;OW)(A;OICI;0x1200a9;;;BU)")
    $folder = New-Object IO.DirectoryInfo (Join-Path $Base "MeridianBench-$([guid]::NewGuid().ToString('N'))")
    if ($PSVersionTable.PSVersion.Major -ge 6) { [IO.FileSystemAclExtensions]::Create($folder, $acl) } else { $folder.Create($acl) }
    $folder.FullName
}
if (-not ('BenchRights' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;

public sealed class BenchProcess {
    [DllImport("kernel32.dll", SetLastError = true)] static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetExitCodeProcess(IntPtr h, out int code);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateProcess(IntPtr h, uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    readonly IntPtr handle;
    public BenchProcess(IntPtr handle, int id) { this.handle = handle; Id = id; }
    ~BenchProcess() { CloseHandle(handle); }
    public int Id { get; private set; }
    public IntPtr Handle { get { return handle; } }
    public bool HasExited { get { return WaitForSingleObject(handle, 0) == 0; } }
    public bool WaitForExit(int ms) { return WaitForSingleObject(handle, ms < 0 ? 0xFFFFFFFF : (uint)ms) == 0; }
    public void WaitForExit() { WaitForExit(-1); }
    public void Kill() { TerminateProcess(handle, 1); }
    public int ExitCode {
        get { int code; if (!GetExitCodeProcess(handle, out code)) throw new Win32Exception(); return code; }
    }
}

public static class BenchRights {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct STARTUPINFO {
        public int cb; public string a, b, c; public int d, e, f, g, h, i, j, flags; public short show, k;
        public IntPtr l, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)] struct STARTUPINFOEX { public STARTUPINFO info; public IntPtr list; }
    [StructLayout(LayoutKind.Sequential)] struct PROCESS_INFORMATION { public IntPtr process, thread; public int pid, tid; }
    [StructLayout(LayoutKind.Sequential)] struct LABEL { public IntPtr sid; public uint attributes; }
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr size);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr which,
        IntPtr value, IntPtr size, IntPtr a, IntPtr b);
    [DllImport("kernel32.dll")] static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr p, uint access, out IntPtr token);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool CreateRestrictedToken(IntPtr token, uint flags,
        uint disable, IntPtr a, uint delete, IntPtr b, uint restrict, IntPtr c, out IntPtr made);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool SetTokenInformation(IntPtr token, int kind, ref LABEL value, int size);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool SetTokenInformation(IntPtr token, int kind, ref IntPtr value, int size);
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool ConvertStringSidToSid(string text, out IntPtr sid);
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool ConvertStringSecurityDescriptorToSecurityDescriptor(
        string text, uint revision, out IntPtr made, IntPtr size);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool GetSecurityDescriptorDacl(IntPtr from, out bool present, out IntPtr acl, out bool byDefault);
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessAsUser(IntPtr token,
        string exe, StringBuilder line, IntPtr a, IntPtr b, bool inherit, uint flags, IntPtr environment, string folder,
        ref STARTUPINFOEX how, out PROCESS_INFORMATION made);

    static void Must(bool ok) { if (!ok) throw new Win32Exception(); }

    static IntPtr Reduced() {
        IntPtr own, token, sid = IntPtr.Zero, access = IntPtr.Zero, acl;
        bool present, byDefault;
        Must(OpenProcessToken(GetCurrentProcess(), 0x8B, out own));   // duplicate, assign, query, set defaults
        try { Must(CreateRestrictedToken(own, 4, 0, IntPtr.Zero, 0, IntPtr.Zero, 0, IntPtr.Zero, out token)); }   // LUA_TOKEN
        finally { CloseHandle(own); }
        try {
            // What the build makes belongs to the user, not to the administrators.
            string user = WindowsIdentity.GetCurrent().User.Value;
            Must(ConvertStringSidToSid(user, out sid));
            Must(SetTokenInformation(token, 4, ref sid, IntPtr.Size));
            Must(ConvertStringSecurityDescriptorToSecurityDescriptor("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;" + user + ")", 1, out access, IntPtr.Zero));
            Must(GetSecurityDescriptorDacl(access, out present, out acl, out byDefault));
            Must(SetTokenInformation(token, 6, ref acl, IntPtr.Size));
            LocalFree(sid); sid = IntPtr.Zero;
            // The integrity level of a program that was started normally.
            Must(ConvertStringSidToSid("S-1-16-8192", out sid));
            LABEL label = new LABEL(); label.sid = sid; label.attributes = 0x20;
            Must(SetTokenInformation(token, 25, ref label, Marshal.SizeOf(typeof(LABEL))));
            return token;
        } catch { CloseHandle(token); throw; }
        finally { LocalFree(sid); LocalFree(access); }
    }

    // `line` is the whole command line. The environment is that of this program.
    public static BenchProcess Start(string line, string folder, string outFile, string errFile) {
        IntPtr token = Reduced();
        try {
            using (FileStream input = new FileStream(Path.GetTempFileName(), FileMode.Open, FileAccess.Read,
                       FileShare.ReadWrite | FileShare.Delete | FileShare.Inheritable, 4096, FileOptions.DeleteOnClose))
            using (FileStream output = Output(outFile))
            using (FileStream error = Output(errFile)) {
                STARTUPINFOEX how = new STARTUPINFOEX();
                how.info.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
                how.info.flags = 0x100;   // the three files below
                how.info.input = input.SafeFileHandle.DangerousGetHandle();
                how.info.output = output.SafeFileHandle.DangerousGetHandle();
                how.info.error = error.SafeFileHandle.DangerousGetHandle();
                PROCESS_INFORMATION made;
                // The list says that it gets these three and nothing else that this program has open.
                IntPtr size = IntPtr.Zero, bytes = (IntPtr)(3 * IntPtr.Size);
                InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref size);
                IntPtr list = Marshal.AllocHGlobal(size), files = Marshal.AllocHGlobal(bytes);
                bool ready = false;
                try {
                    Marshal.Copy(new IntPtr[] { how.info.input, how.info.output, how.info.error }, 0, files, 3);
                    ready = InitializeProcThreadAttributeList(list, 1, 0, ref size);
                    Must(ready);
                    Must(UpdateProcThreadAttribute(list, 0, (IntPtr)0x20002, files, bytes, IntPtr.Zero, IntPtr.Zero));
                    how.list = list;
                    // CREATE_NO_WINDOW and EXTENDED_STARTUPINFO_PRESENT
                    Must(CreateProcessAsUser(token, null, new StringBuilder(line), IntPtr.Zero, IntPtr.Zero, true, 0x08080000,
                        IntPtr.Zero, folder, ref how, out made));
                } finally {
                    if (ready) DeleteProcThreadAttributeList(list);
                    Marshal.FreeHGlobal(list); Marshal.FreeHGlobal(files);
                }
                CloseHandle(made.thread);
                return new BenchProcess(made.process, made.pid);
            }
        } finally { CloseHandle(token); }
    }

    // Also while a program that the build has left behind still writes to it.
    public static string Read(string file, Encoding encoding) {
        using (FileStream from = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        using (StreamReader reader = new StreamReader(from, encoding)) { return reader.ReadToEnd(); }
    }

    static FileStream Output(string file) {
        return new FileStream(file, FileMode.Create, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete | FileShare.Inheritable);
    }
}
'@
}
# Starts a program of a build, with its output in files. $ArgumentLine is ready for a command line. The answer has
# Id, Handle, HasExited, ExitCode, WaitForExit and Kill, as a process has.
# $GitFolder: the source that is compiled. Git refuses a folder that belongs to the administrators to everybody else,
# and a clone made with administrator rights does; many builds ask git for their version.
function Start-BuildProcess([string]$FilePath, [string]$ArgumentLine, [string]$OutFile, [string]$ErrFile, [string]$GitFolder = '') {
    # A full path as it is: Get-Command would take a [ in it for a pattern.
    $program = if ([IO.Path]::IsPathRooted($FilePath)) { $FilePath } else { @(Get-Command -Name $FilePath -CommandType Application -ErrorAction Stop)[0].Path }
    $folder = (Get-Location -PSProvider FileSystem).ProviderPath
    if (-not (Test-HasAdmin)) {
        $p = Start-Process -FilePath $program -ArgumentList $ArgumentLine -WorkingDirectory $folder -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput $OutFile -RedirectStandardError $ErrFile
        $null = $p.Handle   # keeps ExitCode readable after its end
        return $p
    }
    $git = @{}
    if ($GitFolder -and -not $env:GIT_CONFIG_COUNT) {
        $git = @{ GIT_CONFIG_COUNT = '1'; GIT_CONFIG_KEY_0 = 'safe.directory'; GIT_CONFIG_VALUE_0 = $GitFolder.Replace('\', '/') }
    }
    try {
        foreach ($k in $git.Keys) { Set-Item "Env:$k" $git[$k] }
        [BenchRights]::Start(('"' + $program + '" ' + $ArgumentLine), $folder, [IO.Path]::GetFullPath($OutFile), [IO.Path]::GetFullPath($ErrFile))
    } finally { foreach ($k in $git.Keys) { Remove-Item "Env:$k" -ErrorAction SilentlyContinue } }
}
# Ends it with all that it has started, if it still runs: for a caller that is stopped while it waits.
function Stop-BuildProcess($Process) {
    if ($Process -and -not $Process.HasExited) { $null = Invoke-HiddenProcess -FilePath (Get-WindowsTool 'taskkill.exe') -Arguments @('/PID', [string]$Process.Id, '/T', '/F') -TimeoutMs 5000 }
}
# Invoke-HiddenProcess of config.ps1 for a program of a build.
function Invoke-BuildProcess([string]$FilePath, [string[]]$Arguments = @(), [int]$TimeoutMs = 0) {
    if (-not (Test-HasAdmin)) { return Invoke-HiddenProcess -FilePath $FilePath -Arguments $Arguments -TimeoutMs $TimeoutMs }
    $out = $null; $err = $null
    try {
        $out = [IO.Path]::GetTempFileName(); $err = [IO.Path]::GetTempFileName()
        $line = (@($Arguments) | ForEach-Object { ConvertTo-HiddenProcessArgument ([string]$_) }) -join ' '
        $p = Start-BuildProcess $FilePath $line $out $err
        if (-not $p.WaitForExit($(if ($TimeoutMs -gt 0) { $TimeoutMs } else { -1 }))) { Stop-BuildProcess $p; return $null }
        return [pscustomobject]@{ ExitCode = $p.ExitCode; StdOut = [BenchRights]::Read($out, [Console]::OutputEncoding); StdErr = [BenchRights]::Read($err, [Console]::OutputEncoding) }
    } catch { return $null }
    finally { foreach ($f in $out, $err) { if ($f) { Remove-Item -LiteralPath $f -Force -ErrorAction SilentlyContinue } } }
}
