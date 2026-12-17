$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
Add-Type @'
using System;using System.Runtime.InteropServices;
public static class InstantWheel {
 [DllImport("user32",SetLastError=true)] static extern IntPtr SendMessageTimeout(IntPtr h,uint msg,IntPtr w,IntPtr l,uint flags,uint timeout,out IntPtr result);
 public static void Send(IntPtr h,int delta) {
  IntPtr result;
  if(SendMessageTimeout(h,522,(IntPtr)(delta<<16),(IntPtr)((400<<16)|700),2,2000,out result)==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
 }
}
'@
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Instant-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..499){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:000}.txt' -f $i)),"Owned scroll fixture $i")}
$checks=[Collections.Generic.List[object]]::new()
$measurements=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$run=$null
function Assert-Ui([bool]$passed,[string]$check,[string]$detail=''){
 $checks.Add([pscustomobject]@{Check=$check;Passed=$passed;Detail=$detail})
 if(!$passed){throw "$check $detail"}
 "PASS $check $detail"
}
function Key-Ui([int]$key,[int[]]$mods=@()){
 [UiNative]::Key($h,$key,$mods);Start-Sleep -Milliseconds 160;[UiNative]::ResetKeys($h)
}
function Scroll-Ui {
 $element=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindFirst([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::List))
 if(!$element){throw 'No native list'}
 [System.Windows.Automation.ScrollPattern]$element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
}
function Detents-Ui([string]$name,[int]$delta,[int]$count=1){
 $scroll=Scroll-Ui
 $before=$scroll.Current.VerticalScrollPercent
 $watch=[Diagnostics.Stopwatch]::StartNew()
 for($i=0;$i -lt $count;$i++){[InstantWheel]::Send($h,$delta)}
 $immediate=$scroll.Current.VerticalScrollPercent
 $firstMs=$watch.Elapsed.TotalMilliseconds
 Start-Sleep -Milliseconds 220
 $settled=$scroll.Current.VerticalScrollPercent
 $measurements.Add([pscustomobject]@{Name=$name;Delta=$delta;Count=$count;Before=$before;Immediate=$immediate;After220ms=$settled;FirstReadMs=$firstMs})
 Assert-Ui ([Math]::Abs($settled-$immediate) -lt 0.00001) "$name-has-no-delayed-motion" "first=$immediate after220ms=$settled firstReadMs=$firstMs"
 return ($immediate-$before)
}
try {
 $run=Start-Process -FilePath $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 for($i=0;$i -lt 100;$i++){
  $h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id)
  if($h -ne [intptr]::Zero){break}
  Start-Sleep -Milliseconds 100
 }
 Assert-Ui ($h -ne [intptr]::Zero) 'owned-window'
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true)
 [UiNative]::Activate($h);Start-Sleep -Milliseconds 800
 foreach($mode in 6,2){
  Key-Ui (48+$mode) @(17,16)
  $scroll=Scroll-Ui;$scroll.SetScrollPercent(-1,20);Start-Sleep -Milliseconds 150
  $single=@(Detents-Ui "mode-$mode-single" -120)[-1]
  Assert-Ui ($single -gt 0) "mode-$mode-moves-before-wheel-returns"
  $half=@(Detents-Ui "mode-$mode-half" -60)[-1]
  Assert-Ui ([Math]::Abs($half*2-$single) -lt 0.0001) "mode-$mode-preserves-half-detent"
  $reverse=@(Detents-Ui "mode-$mode-reverse" 120)[-1]
  Assert-Ui ([Math]::Abs($reverse+$single) -lt 0.0001) "mode-$mode-reverses-immediately"
  $burst=@(Detents-Ui "mode-$mode-burst" -120 12)[-1]
  Assert-Ui ([Math]::Abs($burst-$single*12) -lt 0.0001) "mode-$mode-keeps-burst-distance"
  $zero=@(Detents-Ui "mode-$mode-zero" 0)[-1]
  Assert-Ui ([Math]::Abs($zero) -lt 0.0001) "mode-$mode-zero-detent-does-not-move"
  $scroll.SetScrollPercent(-1,100);Start-Sleep -Milliseconds 60
  $edge=@(Detents-Ui "mode-$mode-bottom" -120)[-1]
  Assert-Ui ([Math]::Abs($edge) -lt 0.0001) "mode-$mode-bottom-stays-clamped"
 }
 [UiNative]::Capture($h,"$out/final.png",$false)
}finally{
 $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
 $measurements|Export-Csv -LiteralPath "$out/measurements.csv" -NoTypeInformation -Encoding utf8
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
