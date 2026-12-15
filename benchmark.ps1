# Run on an interactive Windows desktop. Leave the test windows in front.
# .\benchmark.ps1 .\target\release\RustExplorer.exe -Rounds 6 -Items 500
# .\benchmark.ps1 -ExplorerOnly -Rounds 3
# Each round uses a new folder shared by both apps. Order alternates.
# Windows caches stay warm. UIA observation includes polling and provider latency.
using namespace System.Windows.Automation
using namespace System.Diagnostics

[CmdletBinding(DefaultParameterSetName='Both')]
param(
    [Parameter(Position=0,ParameterSetName='Both')]
    [string]$ExePath = "$PSScriptRoot\target\release\RustExplorer.exe",
    [Parameter(Mandatory,ParameterSetName='Explorer')][switch]$ExplorerOnly,
    [ValidateRange(1,100)][int]$Rounds = 6,
    [ValidateRange(2,100000)][int]$Items = 500,
    [ValidateRange(1,120)][int]$TimeoutSeconds = 15
)
$ErrorActionPreference = 'Stop'
if (!$ExplorerOnly) { $ExePath = (Get-Item -LiteralPath $ExePath).FullName }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
if (!('BenchmarkWindows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class BenchmarkWindows {
    delegate bool Callback(IntPtr window, IntPtr arg);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback cb, IntPtr arg);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int length);
    [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window, int msg, IntPtr w, IntPtr l);
    public static int Owner(IntPtr window) {
        int pid; GetWindowThreadProcessId(window, out pid); return pid;
    }
    public static bool Close(IntPtr window, int pid) {
        return Owner(window)==pid && PostMessage(window, 0x10, IntPtr.Zero, IntPtr.Zero);
    }
    public static IntPtr[] Windows(int pid) {
        var result = new List<IntPtr>();
        EnumWindows(delegate(IntPtr window, IntPtr arg) {
            if (pid == 0) {
                var name = new StringBuilder(128);
                GetClassName(window, name, name.Capacity);
                if (name.ToString() != "CabinetWClass") return true;
            } else if (Owner(window) != pid) return true;
            if (IsWindowVisible(window)) result.Add(window);
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }
}
'@
}

$rowCondition = [OrCondition]::new(
    [PropertyCondition]::new([AutomationElement]::ControlTypeProperty,[ControlType]::ListItem),
    [PropertyCondition]::new([AutomationElement]::ControlTypeProperty,[ControlType]::DataItem))
$visibleRow = [AndCondition]::new($rowCondition,
    [PropertyCondition]::new([AutomationElement]::IsOffscreenProperty,$false))

function Test-FileRows([IntPtr]$Handle, [string]$Prefix) {
    try {
        $window = [AutomationElement]::FromHandle($Handle)
        $row = $window.FindFirst([TreeScope]::Descendants, $visibleRow)
        if ($null -ne $row -and $row.Current.Name -notlike "$Prefix-??????") {
            $row = $window.FindAll([TreeScope]::Descendants, $visibleRow) |
                Where-Object { $_.Current.Name -like "$Prefix-??????" } | Select-Object -First 1
        }
        $first = $null
        while ($null -ne $row) {
            $info = $row.Current
            if (!$info.IsOffscreen -and $info.Name -like "$Prefix-??????" -and
                $info.BoundingRectangle.IntersectsWith($window.Current.BoundingRectangle)) {
                if ($first -and $first -ne $info.Name) { return $true }
                $first = $info.Name
            }
            $row = [TreeWalker]::ControlViewWalker.GetNextSibling($row)
        }
    } catch [ElementNotAvailableException] { } catch [System.Runtime.InteropServices.COMException] { }
    return $false
}

function Measure-FolderOpen($App, $Round, $Folder, $Prefix) {
    $shell = $App -eq 'Explorer'
    $before = [BenchmarkWindows]::Windows(0)
    $start = [ProcessStartInfo]::new()
    $start.UseShellExecute = $false
    if ($shell) {
        $start.FileName = "$env:WINDIR\explorer.exe"
        $start.Arguments = '/separate,/n,"' + $Folder + '"'
    } else {
        $start.FileName = $ExePath
        $start.Arguments = '"' + $Folder + '"'
    }
    $target = 0
    $clock = [Stopwatch]::new()
    $launchTime = [DateTime]::UtcNow
    $clock.Start()
    $process = [Process]::Start($start)
    try {
        if (!$shell) { $target = $process.Id }
        do {
            foreach ($handle in [BenchmarkWindows]::Windows($target)) {
                if ($before -contains $handle) { continue }
                if (!(Test-FileRows $handle $Prefix)) { continue }
                $clock.Stop()
                $ownerId = [BenchmarkWindows]::Owner($handle)
                $owner = Get-Process -Id $ownerId
                if ($shell -and $owner.ProcessName -ne 'explorer') { throw 'Unexpected window owner' }
                $kind = if ($owner.StartTime.ToUniversalTime() -ge $launchTime) { 'Fresh' } else { 'Reused' }
                # Never close a pre-existing window, a shared tab host, or an unverified window.
                if ($shell) {
                    $tabs = [AutomationElement]::FromHandle($handle).FindAll([TreeScope]::Descendants,
                        [PropertyCondition]::new([AutomationElement]::ControlTypeProperty,[ControlType]::TabItem))
                    if ($tabs.Count -gt 1) { throw 'Multiple tabs detected. Leaving window open.' }
                }
                if (!(Test-FileRows $handle $Prefix) -or ![BenchmarkWindows]::Close($handle,$ownerId)) {
                    throw 'Could not safely close the benchmark window.'
                }
                $wait = [Stopwatch]::StartNew()
                while ([BenchmarkWindows]::Owner($handle) -eq $ownerId) {
                    if ($wait.Elapsed.TotalSeconds -gt 5) { throw 'Window did not close' }
                    Start-Sleep -Milliseconds 20
                }
                if (!$shell -and !$process.WaitForExit(5000)) { throw 'RustExplorer did not exit' }
                if ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds) { throw 'UIA observation exceeded timeout' }
                return [pscustomobject]@{Round=$Round; App=$App; Items=$Items; LauncherPID=$process.Id;
                    WindowPID=$ownerId; Host=$kind; ReadyMs=[math]::Round($clock.Elapsed.TotalMilliseconds,2)}
            }
            Start-Sleep -Milliseconds 10
        } while ($clock.Elapsed.TotalSeconds -lt $TimeoutSeconds)
        throw "$App round $Round timed out waiting for two visible $Prefix files in a new window. Unverified windows left open."
    } finally { $process.Dispose() }
}

Write-Host 'Launch to two visible UIA filenames (ms). Fresh = new window process. Reused = existing process. OS caches retained.'
$samples = [Collections.Generic.List[object]]::new()
for ($round = 1; $round -le $Rounds; $round++) {
    $prefix = 'bench' + [guid]::NewGuid().ToString('N').Substring(0,12)
    $folder = Join-Path ([IO.Path]::GetTempPath()) $prefix
    $null = New-Item -ItemType Directory -Path $folder
    try {
        for ($i = 1; $i -le $Items; $i++) {
            [IO.File]::WriteAllText([IO.Path]::Combine($folder,('{0}-{1:D6}' -f $prefix,$i)), 'benchmark')
        }
        $apps = if ($ExplorerOnly) { 'Explorer' } elseif ($round % 2) { 'Explorer','RustExplorer' } else { 'RustExplorer','Explorer' }
        foreach ($app in $apps) {
            $sample = Measure-FolderOpen $app $round $folder $prefix
            $samples.Add($sample)
            $sample
            Start-Sleep -Milliseconds 500
        }
    } finally {
        Remove-Item -LiteralPath $folder -Recurse -Force
    }
}
foreach ($group in ($samples | Group-Object App,Host)) {
    $times = @($group.Group.ReadyMs | Sort-Object)
    $n = $times.Count
    $median = ($times[[math]::Floor(($n-1)/2)] + $times[[math]::Floor($n/2)]) / 2
    Write-Host ('{0}  n={1}  median={2:F2} ms  min={3}  max={4}' -f $group.Name,$n,$median,$times[0],$times[-1])
}
