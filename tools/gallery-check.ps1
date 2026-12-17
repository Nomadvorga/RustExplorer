$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path @("$PSScriptRoot/ui-native.cs","$PSScriptRoot/scroll-native.cs") -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq,System.Threading.Thread,System.Diagnostics.Process,System.ComponentModel.Primitives
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$env:RE_DIAGNOSTICS="$out/trace.txt"
$script:checks=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$run=$null
$viewKeyPath='Software\RustExplorer\FolderViews'
$galleryPath='::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}'
$originalGallery=@{}
function Gallery-Records {
 $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($viewKeyPath)
 try {if($key){foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24) -eq $galleryPath){[pscustomobject]@{Name=$name;Bytes=$bytes}}}}} finally {if($key){$key.Dispose()}}
}
foreach($record in @(Gallery-Records)){$originalGallery[$record.Name]=$record.Bytes}
# Restore the user's previous Gallery preference in finally, including the absent case.
$key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($viewKeyPath,$true)
try {if($key){foreach($name in $originalGallery.Keys){$key.DeleteValue($name,$false)}}} finally {if($key){$key.Dispose()}}
function Pause-Ui([int]$ms=240){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){
 $script:checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail})
 if(!$ok){throw "FAIL: $name $detail"};"PASS: $name $detail"
}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function Items-Ui {
 @([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList '"::{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}"' -PassThru
 for($i=0;$i -lt 100;$i++){Pause-Ui 100;$h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);if($h -ne [intptr]::Zero){break}}
 Assert-Ui ($h -ne [intptr]::Zero) 'owned-gallery-window'
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true);[UiNative]::Activate($h)
 for($i=0;$i -lt 180;$i++){$items=@(Items-Ui);if($items.Count -gt 0){break};Pause-Ui 200}
 Assert-Ui ($items.Count -gt 0 -and $items.Count -lt 150) 'visible-gallery-items' "count=$($items.Count)"
  $initial=$items[0].Current.HelpText
 Assert-Ui (Test-Path -LiteralPath $items[0].Current.HelpText -PathType Leaf) 'gallery-item-real-file' $items[0].Current.HelpText
  Assert-Ui ([UiNative]::List($h) -eq [intptr]::Zero) 'native-gallery-view-hidden'
  if($env:RE_GALLERY_DENSE -eq '1') {
   foreach($detent in 1..20){[void][UiNative]::PostMessage($h,522,(((-120)-shl 16)-bor 8),((400-shl 16)-bor 700));Pause-Ui 60}
   Pause-Ui 1500
   $saved=@(Gallery-Records)
   Assert-Ui ($saved.Count -eq 1 -and [BitConverter]::ToInt32($saved[0].Bytes,12) -eq 800) 'gallery-minimum-zoom'
   Pause-Ui 20000
   foreach($phase in @('dense-idle','dense-scroll','dense-settled')) {
    if($phase -eq 'dense-settled'){Pause-Ui 6000}
    $measurement=[ScrollMeasurement]::new($h,$h,4000,60,($phase -eq 'dense-scroll'))
    while(!$measurement.Done){Pause-Ui 200}
    if($measurement.Error){throw $measurement.Error}
    $measurement.Samples|Export-Csv "$out/$phase-samples.csv" -NoTypeInformation -Encoding utf8
    $run.Refresh()
    [pscustomobject]@{Phase=$phase;CpuMilliseconds=$measurement.CpuMilliseconds;ElapsedMilliseconds=$measurement.ElapsedMilliseconds;CpuPercentMachine=100*$measurement.CpuMilliseconds/$measurement.ElapsedMilliseconds/[Environment]::ProcessorCount;Wheels=$measurement.WheelMessages;PrivateMiB=$run.PrivateMemorySize64/1MB;WorkingMiB=$run.WorkingSet64/1MB;VisibleItems=@(Items-Ui).Count}|ConvertTo-Json -Compress|Add-Content "$out/resources.jsonl"
    [UiNative]::Capture($h,"$out/$phase.png",$false)
   }
   return
  }
 Pause-Ui 4000;[UiNative]::Capture($h,"$out/top.png",$false)
 $p=$run.TotalProcessorTime.TotalMilliseconds;$at=[DateTime]::UtcNow
 Pause-Ui 2000;$run.Refresh()
  [pscustomobject]@{Phase='startup';CpuMilliseconds=$run.TotalProcessorTime.TotalMilliseconds-$p;ElapsedMilliseconds=([DateTime]::UtcNow-$at).TotalMilliseconds;PrivateMiB=$run.PrivateMemorySize64/1MB;WorkingMiB=$run.WorkingSet64/1MB}|ConvertTo-Json -Compress|Add-Content "$out/resources.jsonl"
 for($i=0;$i -lt 20;$i++){[UiNative]::Wheel($h,700,400,-120);Pause-Ui 16};Pause-Ui 450
 $scrolled=@(Items-Ui)
  Assert-Ui ($scrolled.Count -gt 0 -and $scrolled[0].Current.HelpText -ne $initial) 'gallery-wheel-changes-viewport'
 [UiNative]::Capture($h,"$out/scrolled.png",$false)
 for($i=0;$i -lt 20;$i++){[UiNative]::Wheel($h,700,400,120);Pause-Ui 16};Pause-Ui 450
  Assert-Ui (@(Items-Ui|Where-Object {$_.Current.HelpText -eq $initial}).Count -eq 1) 'gallery-return-keeps-cached-file'
 [UiNative]::Capture($h,"$out/returned.png",$false)
 $items=@(Items-Ui);$first=$items[0];$before=$first.Current.BoundingRectangle
 $selection=$first.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern);$selection.Select();Pause-Ui
 Assert-Ui ($selection.Current.IsSelected) 'gallery-native-selection'
 $r=$first.Current.BoundingRectangle
 $at=[DateTime]::UtcNow
  [UiNative]::FocusControl($h);Key-Ui 93
  for($wait=0;$wait -lt 120;$wait++){Pause-Ui 100;$menus=@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'});if($menus.Count -gt 0){break}}
 [UiNative]::Capture($h,"$out/context-attempt.png")
 Assert-Ui ($menus.Count -gt 0) 'gallery-real-context-menu' "elapsed=$(([DateTime]::UtcNow-$at).TotalMilliseconds)"
 [UiNative]::Capture($h,"$out/context.png");Key-Ui 27
 [void][UiNative]::MoveWindow($h,0,0,920,720,$true);Pause-Ui 700
 $small=@(Items-Ui);Assert-Ui ($small.Count -gt 0 -and $small[0].Current.BoundingRectangle.Width -ne $before.Width) 'gallery-resize-reflows'
 [UiNative]::Capture($h,"$out/resized.png",$false)
  $old=@($small | ForEach-Object {$_.Current.BoundingRectangle.ToString()}) -join ';'
  # Several detents cross a justified-row threshold; one detent may keep the same row.
  foreach($detent in 1..4){[void][UiNative]::PostMessage($h,522,((120-shl 16)-bor 8),((400-shl 16)-bor 700));Pause-Ui 100};Pause-Ui 500
  $new=@(Items-Ui|ForEach-Object {$_.Current.BoundingRectangle.ToString()}) -join ';'
   Assert-Ui ($new -ne $old) 'gallery-zoom-reflows'
   $saved=@(Gallery-Records)
   Assert-Ui ($saved.Count -eq 1 -and [BitConverter]::ToInt32($saved[0].Bytes,8) -eq -1 -and [BitConverter]::ToInt32($saved[0].Bytes,12) -gt 1600) 'gallery-zoom-saved'
 [UiNative]::Capture($h,"$out/zoomed.png",$false)
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true);Pause-Ui 700
 $measurement=[ScrollMeasurement]::new($h,$h,12000,60,$true)
 while(!$measurement.Done){Pause-Ui 200}
 if($measurement.Error){throw $measurement.Error}
 $measurement.Samples|Export-Csv "$out/scroll-samples.csv" -NoTypeInformation -Encoding utf8
 [pscustomobject]@{Phase='scroll';CpuMilliseconds=$measurement.CpuMilliseconds;ElapsedMilliseconds=$measurement.ElapsedMilliseconds;CpuPercentMachine=100*$measurement.CpuMilliseconds/$measurement.ElapsedMilliseconds/[Environment]::ProcessorCount;Wheels=$measurement.WheelMessages}|ConvertTo-Json -Compress|Add-Content "$out/resources.jsonl"
 Assert-Ui ($measurement.WheelMessages -eq 720) 'gallery-scroll-stress'
 Pause-Ui 1000;[UiNative]::Capture($h,"$out/after-stress.png",$false)
 Key-Ui 36;Pause-Ui 300
  Assert-Ui (@(Items-Ui|Where-Object {$_.Current.HelpText -eq $initial}).Count -eq 1) 'gallery-home-key'
 Key-Ui 35;Pause-Ui 300
  Assert-Ui ((@(Items-Ui))[0].Current.HelpText -ne $initial) 'gallery-end-key'
 Key-Ui 36;Pause-Ui 300
 Key-Ui 116;Pause-Ui 1800
  Assert-Ui (@(Items-Ui).Count -gt 0) 'gallery-refresh'
  Pause-Ui 4000;$run.Refresh();$p=$run.TotalProcessorTime.TotalMilliseconds;$at=[DateTime]::UtcNow
  Pause-Ui 3000;$run.Refresh()
  [pscustomobject]@{Phase='settled';CpuMilliseconds=$run.TotalProcessorTime.TotalMilliseconds-$p;ElapsedMilliseconds=([DateTime]::UtcNow-$at).TotalMilliseconds;PrivateMiB=$run.PrivateMemorySize64/1MB;WorkingMiB=$run.WorkingSet64/1MB;Handles=$run.HandleCount}|ConvertTo-Json -Compress|Add-Content "$out/resources.jsonl"
 } finally {
  if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)) {
   [UiNative]::Capture($h,"$out/final.png")
   [System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|ForEach-Object {[pscustomobject]@{Name=$_.Current.Name;Class=$_.Current.ClassName;Type=$_.Current.ControlType.ProgrammaticName}}|Export-Csv "$out/final-tree.csv" -NoTypeInformation -Encoding utf8
  }
 $script:checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
  if($run -and !$run.WaitForExit(3000)){$run.Kill()}
  $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($viewKeyPath,$true)
  try {if($key){foreach($record in @(Gallery-Records)){$key.DeleteValue($record.Name,$false)};foreach($name in $originalGallery.Keys){$key.SetValue($name,$originalGallery[$name],[Microsoft.Win32.RegistryValueKind]::Binary)}}} finally {if($key){$key.Dispose()}}
}
