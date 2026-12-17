$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path @("$PSScriptRoot/ui-native.cs","$PSScriptRoot/scroll-native.cs") -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq,System.Threading.Thread,System.Diagnostics.Process,System.ComponentModel.Primitives
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_SCROLL_PATH -or !$env:RE_UI_OUT){throw 'RE_EXE, RE_SCROLL_PATH and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$rows=[Collections.Generic.List[object]]::new()
$gpu=[Collections.Generic.List[object]]::new()
$memory=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$owned=$null
function Gpu-Sample([int]$processId,[string]$phase){
 foreach($engine in Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter "Name LIKE 'pid_${processId}_%'" -ErrorAction Stop){
  $gpu.Add([pscustomobject]@{Phase=$phase;Name=$engine.Name;RunningTime=[double]$engine.RunningTime;Timestamp=[double]$engine.Timestamp_Sys100NS})
 }
 foreach($adapter in Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid_${processId}_%'" -ErrorAction Stop){
  $memory.Add([pscustomobject]@{Phase=$phase;Name=$adapter.Name;DedicatedMiB=$adapter.DedicatedUsage/1MB;SharedMiB=$adapter.SharedUsage/1MB;CommittedMiB=$adapter.TotalCommitted/1MB})
 }
}
try {
 $owned=Start-Process -FilePath $env:RE_EXE -ArgumentList @('"'+$env:RE_SCROLL_PATH+'"') -PassThru
 for($wait=0;$wait -lt 100;$wait++){$h=[UiNative]::Frame('RustExplorerFrame',$null,$owned.Id);if($h -ne [intptr]::Zero){break};Start-Sleep -Milliseconds 100}
 if($h -eq [intptr]::Zero){throw 'Owned window not found'}
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true)
 Start-Sleep -Seconds 3
 [UiNative]::Activate($h)
 [UiNative]::Key($h,54,@(17,16));Start-Sleep -Milliseconds 350;[UiNative]::ResetKeys($h)
  $list=[UiNative]::List($h)
  if($list -ne [intptr]::Zero){$element=[System.Windows.Automation.AutomationElement]::FromHandle($list)}else{
   $list=$h
   $frame=[System.Windows.Automation.AutomationElement]::FromHandle($h)
   $condition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::List)
   $element=$frame.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
   if(!$element){throw 'Filesystem list not found'}
  }
 $scroll=$null
  if(!$element.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern,[ref]$scroll)){throw 'Filesystem list has no scroll provider'}
 $scroll=[System.Windows.Automation.ScrollPattern]$scroll
 if(!$scroll.Current.VerticallyScrollable){throw 'The selected folder is not scrollable'}
 $scroll.SetScrollPercent(-1,0);Start-Sleep -Milliseconds 400
 $initial=$scroll.Current.VerticalScrollPercent
 [UiNative]::Capture($h,"$out/top.png",$false)
 for($i=0;$i -lt 30;$i++){[UiNative]::Wheel($list,700,400,-120);Start-Sleep -Milliseconds 16}
 Start-Sleep -Milliseconds 250
 $moved=$scroll.Current.VerticalScrollPercent
 [UiNative]::Capture($h,"$out/scrolled.png",$false)
 if($moved -le $initial){throw "Scroll proof failed: $initial -> $moved"}
 "Verified scrolling: $initial -> $moved percent; desktop=$([UiNative]::Desktop())"
 $scroll.SetScrollPercent(-1,0);Start-Sleep -Seconds 2
 foreach($phase in @('idle','scroll','settled')){
  $duration=if($phase -eq 'scroll'){12000}else{4000}
  $measurement=[ScrollMeasurement]::new($h,$list,$duration,60,($phase -eq 'scroll'))
  while(!$measurement.Done){Gpu-Sample $owned.Id $phase;Start-Sleep -Milliseconds 700}
  if($measurement.Error){throw $measurement.Error}
  foreach($sample in $measurement.Samples){$rows.Add([pscustomobject]@{Phase=$phase;Milliseconds=$sample.Milliseconds;CpuMilliseconds=$sample.CpuMilliseconds;PrivateMiB=$sample.PrivateMiB;WorkingMiB=$sample.WorkingMiB;Handles=$sample.Handles;Gdi=$sample.Gdi;User=$sample.User})}
   $row=[pscustomobject]@{Phase=$phase;CpuMilliseconds=$measurement.CpuMilliseconds;ElapsedMilliseconds=$measurement.ElapsedMilliseconds;CpuPercentMachine=100*$measurement.CpuMilliseconds/$measurement.ElapsedMilliseconds/[Environment]::ProcessorCount;CpuPercentCore=100*$measurement.CpuMilliseconds/$measurement.ElapsedMilliseconds;Wheels=$measurement.WheelMessages;ReorderEvents=$measurement.ReorderEvents;SelectionEvents=$measurement.SelectionEvents;FocusEvents=$measurement.FocusEvents;ScrollPercent=$scroll.Current.VerticalScrollPercent}
  $row | ConvertTo-Json -Compress | Add-Content -LiteralPath "$out/summary.jsonl"
  $row | ConvertTo-Json -Compress
  }
  $scroll.SetScrollPercent(-1,0);Start-Sleep -Milliseconds 500
  for($i=0;$i -lt 120;$i++){[UiNative]::Wheel($list,700,400,-120);Start-Sleep -Milliseconds 2}
  Start-Sleep -Milliseconds 1000
  $proof=[pscustomobject]@{Messages=120;Delta=-14400;ScrollPercent=$scroll.Current.VerticalScrollPercent;Executable=$env:RE_EXE;Sha256=(Get-FileHash -LiteralPath $env:RE_EXE -Algorithm SHA256).Hash;Folder=$env:RE_SCROLL_PATH;LogicalProcessors=[Environment]::ProcessorCount}
  $proof | ConvertTo-Json | Set-Content -LiteralPath "$out/distance.json" -Encoding utf8
  [UiNative]::Capture($h,"$out/final-distance.png",$false)
}finally{
 $rows | Export-Csv -LiteralPath "$out/samples.csv" -NoTypeInformation -Encoding utf8
 $gpu | Export-Csv -LiteralPath "$out/gpu.csv" -NoTypeInformation -Encoding utf8
 $memory | Export-Csv -LiteralPath "$out/gpu-memory.csv" -NoTypeInformation -Encoding utf8
 if($owned){if($h -ne [intptr]::Zero){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,[intptr]::Zero,[intptr]::Zero)};if(!$owned.WaitForExit(3000)){$owned.Kill()}}
}
