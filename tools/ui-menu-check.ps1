$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Menu-'+[guid]::NewGuid().ToString('N').Substring(0,8))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..7){[IO.File]::WriteAllText((Join-Path $fixture ('Document {0:00}.txt' -f $i)),"Owned menu validation file $i")}
$h=[intptr]::Zero
$run=$null
function Pause-Ui([int]$ms=240){Start-Sleep -Milliseconds $ms}
function Popups-Ui { @([UiNative]::Popups($h) | Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}) }
try {
 $run=Start-Process $env:RE_EXE -ArgumentList "`"$fixture`"" -PassThru
 for($i=0;$i -lt 100;$i++){Pause-Ui 100;$h=[UiNative]::Frame('RustExplorerFrame',(Split-Path $fixture -Leaf),$run.Id);if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'No owned window'}
 [void][UiNative]::MoveWindow($h,0,0,1100,732,$true)
  [UiNative]::Activate($h)
 [UiNative]::Point($h,500,440,'click');Pause-Ui 900
  foreach($step in 1..5){
  [UiNative]::Point($h,500,440);Pause-Ui 100
  "Before $step $([UiNative]::ThreadState($h))"
  [UiNative]::Point($h,478,112,'click');Pause-Ui 350
  $popups=@(Popups-Ui)
  "Opened $step popups=$($popups -join ',') $([UiNative]::ThreadState($h)) $([UiNative]::PointerState($h))"
  [UiNative]::Capture($h,"$out/menu-$step.png")
  if($popups.Count -ne 1){
   [void][UiNative]::PostMessage($h,513,1,((112-shl 16)-bor 478));[void][UiNative]::PostMessage($h,514,0,((112-shl 16)-bor 478));Pause-Ui 350
   "Posted click popups=$(@(Popups-Ui) -join ',') $([UiNative]::ThreadState($h))"
   [UiNative]::Capture($h,"$out/menu-$step-posted.png")
   throw "Menu did not open at step $step"
  }
  [UiNative]::Key($h,36);Pause-Ui
  $r=[UiNative]::Bounds($popups[0])
   # Cursor APIs are unavailable on an inactive desktop. The stationary-pointer
   # regression was also checked during the original interactive validation.
   $pointer=[Drawing.Point]::Empty
   if([UiNative]::GetCursorPos([ref]$pointer)){
    [void][UiNative]::PostMessage($popups[0],512,0,((($pointer.Y-$r.Top)-shl 16)-bor (($pointer.X-$r.Left)-band 65535)));Pause-Ui
   }
  [UiNative]::Capture($h,"$out/menu-$step-home.png")
  [UiNative]::Key($h,13);Pause-Ui
  [UiNative]::Capture($h,"$out/menu-$step-enter.png")
  "Selected $step popups=$(@(Popups-Ui) -join ',') $([UiNative]::ThreadState($h))"
   if(@(Popups-Ui).Count -ne 0){throw "Keyboard selection was lost at step $step"}
  }
  foreach($direction in @(@('descending',5,'Document 07*'),@('ascending',4,'Document 00*'))){
   [UiNative]::Point($h,500,440);Pause-Ui 100
   [UiNative]::Point($h,478,112,'click');Pause-Ui 350
   if(@(Popups-Ui).Count -ne 1){throw "No sort menu for $($direction[0])"}
   [UiNative]::Key($h,36);Pause-Ui
   foreach($step in 1..$direction[1]){[UiNative]::Key($h,40);Pause-Ui}
   [UiNative]::Capture($h,"$out/sort-$($direction[0])-keyboard.png")
   [UiNative]::Key($h,13);Pause-Ui
   if(@(Popups-Ui).Count -ne 0){throw "Sort menu did not close for $($direction[0])"}
   for($wait=0;$wait -lt 20;$wait++){
    $elements=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
    $items=@($elements | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -like 'Document*' -and !$_.Current.IsOffscreen} | Sort-Object {$_.Current.BoundingRectangle.Top},{$_.Current.BoundingRectangle.Left})
    if($items.Count -gt 0 -and $items[0].Current.Name -like $direction[2]){break}
    Pause-Ui 100
   }
   [UiNative]::Capture($h,"$out/sort-$($direction[0]).png")
   if($items.Count -eq 0 -or $items[0].Current.Name -notlike $direction[2]){throw "Sort $($direction[0]) failed: $($items.Current.Name -join ', ')"}
   "PASS: $($direction[0]) $($items.Current.Name -join ', ')"
  }
} finally {
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(2500)){$run.Kill()}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
