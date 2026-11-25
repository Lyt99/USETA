param([Parameter(Mandatory=$true)][string]$Node, [Parameter(Mandatory=$true)][string]$Worker, [Parameter(Mandatory=$true)][string]$Config, [Parameter(Mandatory=$true)][string]$PublicDir, [switch]$NoMemoryLimit, [switch]$BuildProbe)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class SandboxLauncher {
    const uint CREATE_SUSPENDED = 4, EXTENDED_STARTUPINFO_PRESENT = 0x80000;
    const uint JOB_OBJECT_LIMIT_PROCESS_MEMORY = 0x100, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000;
    [StructLayout(LayoutKind.Sequential)] struct SECURITY_CAPABILITIES { public IntPtr AppContainerSid, Capabilities; public uint CapabilityCount, Reserved; }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct STARTUPINFO { public int cb; public string reserved, desktop, title; public int x,y,xSize,ySize,xChars,yChars,fill,flags; public short show, reserved2; public IntPtr reservedPtr, stdin, stdout, stderr; }
    [StructLayout(LayoutKind.Sequential)] struct STARTUPINFOEX { public STARTUPINFO startup; public IntPtr attributes; }
    [StructLayout(LayoutKind.Sequential)] struct PROCESS_INFORMATION { public IntPtr process, thread; public uint processId, threadId; }
    [StructLayout(LayoutKind.Sequential)] struct BASIC_LIMIT { public long perProcessTime, perJobTime; public uint flags; public UIntPtr minWorking, maxWorking; public uint activeProcesses; public UIntPtr affinity; public uint priority, scheduling; }
    [StructLayout(LayoutKind.Sequential)] struct IO_COUNTERS { public ulong readOps, writeOps, otherOps, readBytes, writeBytes, otherBytes; }
    [StructLayout(LayoutKind.Sequential)] struct EXTENDED_LIMIT { public BASIC_LIMIT basic; public IO_COUNTERS io; public UIntPtr processMemory, jobMemory, peakProcess, peakJob; }
    [StructLayout(LayoutKind.Sequential)] struct BASIC_ACCOUNTING { public long totalUserTime, totalKernelTime, periodUserTime, periodKernelTime; public uint totalPageFaults, totalProcesses, activeProcesses, terminatedProcesses; }
    [DllImport("userenv.dll", CharSet=CharSet.Unicode)] static extern int CreateAppContainerProfile(string name, string display, string description, IntPtr capabilities, uint count, out IntPtr sid);
    [DllImport("userenv.dll", CharSet=CharSet.Unicode)] static extern int DeleteAppContainerProfile(string name);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool ConvertSidToStringSid(IntPtr sid, out IntPtr text);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
    [DllImport("advapi32.dll")] static extern IntPtr FreeSid(IntPtr sid);
    [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr CreateJobObject(IntPtr security, string name);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool SetInformationJobObject(IntPtr job, int cls, ref EXTENDED_LIMIT info, uint length);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool QueryInformationJobObject(IntPtr job, int cls, out BASIC_ACCOUNTING info, uint length, out uint returned);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr size);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr attribute, IntPtr value, IntPtr size, IntPtr previous, IntPtr returned);
    [DllImport("kernel32.dll")] static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool CreateProcess(string app, StringBuilder command, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string cwd, ref STARTUPINFOEX startup, out PROCESS_INFORMATION info);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError=true)] static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError=true)] static extern uint WaitForSingleObject(IntPtr handle, uint ms);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool TerminateJobObject(IntPtr job, uint code);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool TerminateProcess(IntPtr process, uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    static void Check(bool ok, string where) { if (!ok) { int error=Marshal.GetLastWin32Error(); throw new Win32Exception(error, where + " Win32Error=" + error); } }
    public static string Run(string node, string worker, string config, string dir, bool limitMemory, bool buildProbe) {
        string profile = "JsSandboxExperiment-" + Guid.NewGuid().ToString("N");
        IntPtr sid=IntPtr.Zero, sidText=IntPtr.Zero, job=IntPtr.Zero, list=IntPtr.Zero, capsPtr=IntPtr.Zero, childPolicyPtr=IntPtr.Zero;
        PROCESS_INFORMATION pi = new PROCESS_INFORMATION(); bool initialized=false, created=false, resumed=false;
        try {
            int hr=CreateAppContainerProfile(profile, profile, "Temporary local experiment", IntPtr.Zero, 0, out sid);
            if (hr != 0) throw new Exception("CreateAppContainerProfile HRESULT 0x" + hr.ToString("X8"));
            created=true;
            Check(ConvertSidToStringSid(sid, out sidText), "ConvertSidToStringSid");
            string sidString=Marshal.PtrToStringUni(sidText);
            var acl = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo {
                FileName="icacls.exe", Arguments="\"" + dir + "\" /grant *" + sidString + ":(OI)(CI)M /T /C",
                UseShellExecute=false, CreateNoWindow=true, RedirectStandardOutput=true, RedirectStandardError=true });
            string aclOut=acl.StandardOutput.ReadToEnd(); string aclErr=acl.StandardError.ReadToEnd(); acl.WaitForExit();
            if (acl.ExitCode != 0) throw new Exception("icacls failed: " + aclOut + aclErr);
            // Grant read/list on the synthetic parent directory only, not its files.
            var parentAcl = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo {
                FileName="icacls.exe", Arguments="\"" + System.IO.Path.GetDirectoryName(dir) + "\" /grant *" + sidString + ":(RX)",
                UseShellExecute=false, CreateNoWindow=true, RedirectStandardOutput=true, RedirectStandardError=true });
            string parentOut=parentAcl.StandardOutput.ReadToEnd(); string parentErr=parentAcl.StandardError.ReadToEnd(); parentAcl.WaitForExit();
            if (parentAcl.ExitCode != 0) throw new Exception("parent icacls failed: " + parentOut + parentErr);
            job=CreateJobObject(IntPtr.Zero, null); Check(job!=IntPtr.Zero, "CreateJobObject");
            EXTENDED_LIMIT limits=new EXTENDED_LIMIT(); limits.basic.flags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | (limitMemory ? JOB_OBJECT_LIMIT_PROCESS_MEMORY : 0); limits.processMemory=(UIntPtr)(limitMemory ? 256UL*1024*1024 : 0);
            Check(SetInformationJobObject(job, 9, ref limits, (uint)Marshal.SizeOf(typeof(EXTENDED_LIMIT))), "SetInformationJobObject");
            IntPtr size=IntPtr.Zero; InitializeProcThreadAttributeList(IntPtr.Zero, 2, 0, ref size);
            if (size == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "attribute list size");
            list=Marshal.AllocHGlobal(size); Check(InitializeProcThreadAttributeList(list, 2, 0, ref size), "InitializeProcThreadAttributeList"); initialized=true;
            var caps=new SECURITY_CAPABILITIES { AppContainerSid=sid };
            capsPtr=Marshal.AllocHGlobal(Marshal.SizeOf(typeof(SECURITY_CAPABILITIES))); Marshal.StructureToPtr(caps, capsPtr, false);
            Check(UpdateProcThreadAttribute(list, 0, (IntPtr)0x00020009, capsPtr, (IntPtr)Marshal.SizeOf(typeof(SECURITY_CAPABILITIES)), IntPtr.Zero, IntPtr.Zero), "UpdateProcThreadAttribute");
            childPolicyPtr=Marshal.AllocHGlobal(sizeof(uint)); Marshal.WriteInt32(childPolicyPtr, 1);
            Check(UpdateProcThreadAttribute(list, 0, (IntPtr)0x0002000E, childPolicyPtr, (IntPtr)sizeof(uint), IntPtr.Zero, IntPtr.Zero), "UpdateProcThreadAttribute child policy");
            STARTUPINFOEX startup=new STARTUPINFOEX(); startup.startup.cb=Marshal.SizeOf(typeof(STARTUPINFOEX)); startup.attributes=list;
            var cmd=buildProbe
                ? new StringBuilder("\""+node+"\" \".\\"+System.IO.Path.GetFileName(worker)+"\" --bundle --loader:.txt=text --tsconfig-raw={} --outfile=bundle.js")
                : new StringBuilder("\""+node+"\" \""+worker+"\" "+config);
            Check(CreateProcess(node, cmd, IntPtr.Zero, IntPtr.Zero, false, CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT, IntPtr.Zero, dir, ref startup, out pi), "CreateProcess AppContainer");
            Check(AssignProcessToJobObject(job, pi.process), "AssignProcessToJobObject");
            Check(ResumeThread(pi.thread)!=0xffffffff, "ResumeThread"); resumed=true;
            uint wait=WaitForSingleObject(pi.process, 5000);
            if (wait==258) {
                BASIC_ACCOUNTING accounting; uint returned;
                bool gotAccounting=QueryInformationJobObject(job, 1, out accounting, (uint)Marshal.SizeOf(typeof(BASIC_ACCOUNTING)), out returned);
                string info=gotAccounting ? "; job_total=" + accounting.totalProcesses + "; job_active=" + accounting.activeProcesses : "; job_accounting_unavailable=" + Marshal.GetLastWin32Error();
                Check(TerminateJobObject(job, 124), "TerminateJobObject"); WaitForSingleObject(pi.process, 5000);
                return "timeout; job terminated" + info;
            }
            if (wait!=0) throw new Win32Exception(Marshal.GetLastWin32Error(), "WaitForSingleObject " + wait);
            uint exit; Check(GetExitCodeProcess(pi.process, out exit), "GetExitCodeProcess");
            return "exit=" + exit;
        } finally {
            if (pi.process!=IntPtr.Zero && !resumed) TerminateProcess(pi.process, 125);
            if (job!=IntPtr.Zero) CloseHandle(job);
            if (pi.thread!=IntPtr.Zero) CloseHandle(pi.thread);
            if (pi.process!=IntPtr.Zero) CloseHandle(pi.process);
            if (initialized) DeleteProcThreadAttributeList(list);
            if (list!=IntPtr.Zero) Marshal.FreeHGlobal(list);
            if (capsPtr!=IntPtr.Zero) Marshal.FreeHGlobal(capsPtr);
            if (childPolicyPtr!=IntPtr.Zero) Marshal.FreeHGlobal(childPolicyPtr);
            if (sidText!=IntPtr.Zero) LocalFree(sidText);
            if (sid!=IntPtr.Zero) FreeSid(sid);
            if (created) { int cleanup=DeleteAppContainerProfile(profile); if (cleanup!=0) Console.Error.WriteLine("PROFILE_CLEANUP_FAILED " + profile + " 0x" + cleanup.ToString("X8")); }
        }
    }
}
'@
try { $r = [SandboxLauncher]::Run($Node, $Worker, $Config, $PublicDir, (-not $NoMemoryLimit.IsPresent), $BuildProbe.IsPresent); Write-Output "LAUNCH_RESULT $r" }
catch { Write-Output ("LAUNCH_FAILED " + $_.Exception.ToString()); exit 1 }
