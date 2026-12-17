param([Parameter(Mandatory)][string]$Script,[string]$Log)
$ErrorActionPreference='Stop'
$Script=(Resolve-Path -LiteralPath $Script).Path
if(!$Log){$Log="$Script.log"}
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($Log)))
Add-Type @'
using System;using System.Runtime.InteropServices;
public static class UiIsolated {
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] struct Start {public int Size; public string Reserved,Desktop,Title;public int X,Y,Width,Height,CharsX,CharsY,Fill,Flags;public short Show,ReservedSize;public IntPtr ReservedData,In,Out,Error;}
 [StructLayout(LayoutKind.Sequential)] struct Info {public IntPtr Process,Thread;public uint Pid,Tid;}
 [DllImport("user32",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktop(string name,IntPtr device,IntPtr mode,int flags,int access,IntPtr attributes);
 [DllImport("user32")] static extern bool CloseDesktop(IntPtr h);
 [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool CreateProcess(string app,string command,IntPtr pa,IntPtr ta,bool inherit,int flags,IntPtr env,string dir,ref Start si,out Info pi);
 [DllImport("kernel32")] static extern uint WaitForSingleObject(IntPtr h,uint timeout);
 [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr h,out uint code);
 [DllImport("kernel32")] static extern bool CloseHandle(IntPtr h);
 public static uint Run(string command) {
  string name="RustParity"+Guid.NewGuid().ToString("N");var desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x1ff,IntPtr.Zero);
  if(desk==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
   try {var si=new Start();si.Size=Marshal.SizeOf(si);si.Desktop=name;Info pi;
    if(!CreateProcess(null,command,IntPtr.Zero,IntPtr.Zero,false,0x8000000,IntPtr.Zero,null,ref si,out pi))throw new System.ComponentModel.Win32Exception();
    CloseHandle(pi.Thread);try{if(WaitForSingleObject(pi.Process,1800000)!=0)throw new Exception("UI run exceeded 30 minutes");uint exit;GetExitCodeProcess(pi.Process,out exit);return exit;}finally{CloseHandle(pi.Process);}
   }finally{CloseDesktop(desk);}
 }
}
'@
$escapedScript=$Script.Replace("'","''");$escapedLog=$Log.Replace("'","''")
$encoded=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes("`$env:RE_UI_INPUT='0'; try { & '$escapedScript' *> '$escapedLog'; exit 0 } catch { `$_ | Out-String | Add-Content -LiteralPath '$escapedLog'; exit 1 }"))
$exit=[UiIsolated]::Run("`"$PSHOME\pwsh.exe`" -NoProfile -EncodedCommand $encoded")
Get-Content -LiteralPath $Log -Tail 28
if($exit -ne 0){throw "UI run failed ($exit). Log: $Log"}
