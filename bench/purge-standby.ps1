# Empty the Windows file cache before a cold benchmark: flush modified pages, then purge the standby list (cached file data and metadata). Needs an elevated shell.
# Usage (elevated): pwsh -File bench/purge-standby.ps1. Prints the two NTSTATUS codes; 0x0 means success.
$src = @'
using System; using System.Runtime.InteropServices;
public static class Mem {
  [DllImport("ntdll.dll")] static extern int NtSetSystemInformation(int c, ref int info, int len);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr h, int acc, out IntPtr tok);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool LookupPrivilegeValue(string s, string n, out long luid);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool AdjustTokenPrivileges(IntPtr t, bool d, ref TP n, int l, IntPtr p, IntPtr r);
  [StructLayout(LayoutKind.Sequential, Pack=1)] struct TP { public int Count; public long Luid; public int Attr; }
  [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
  public static void Priv(string name) { IntPtr t; OpenProcessToken(GetCurrentProcess(), 0x28, out t); TP tp = new TP(); tp.Count = 1; tp.Attr = 2; LookupPrivilegeValue(null, name, out tp.Luid); AdjustTokenPrivileges(t, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero); }
  public static int Cmd(int c) { int v = c; return NtSetSystemInformation(80, ref v, 4); }
}
'@
try {
  Add-Type -TypeDefinition $src
  [Mem]::Priv('SeProfileSingleProcessPrivilege'); [Mem]::Priv('SeIncreaseQuotaPrivilege')
  $a = [Mem]::Cmd(3)  # MemoryFlushModifiedList
  $b = [Mem]::Cmd(4)  # MemoryPurgeStandbyList
  "flush=0x{0:X} purge=0x{1:X}" -f $a, $b 
} catch { "ERR $($_.Exception.Message)"  }
