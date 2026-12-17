$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
Add-Type @'
using System;using System.Runtime.InteropServices;
public static class ViewOptionsNative {
 [StructLayout(LayoutKind.Sequential)] struct Point {public int X,Y;}
 [DllImport("user32")] static extern bool ClientToScreen(IntPtr h,ref Point p);
 [DllImport("user32")] public static extern IntPtr SendMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
 [DllImport("user32")] public static extern IntPtr GetDlgItem(IntPtr h,int id);
 [DllImport("user32")] public static extern bool IsWindowEnabled(IntPtr h);
 [DllImport("user32",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessageW(string name);
 public static void Pointer(IntPtr h,int x,int y,uint message,int modifiers){
  var p=new Point();ClientToScreen(h,ref p);SendMessageW(h,message,(IntPtr)modifiers,(IntPtr)(((y-p.Y)<<16)|((x-p.X)&65535)));
 }
}
'@
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'Run on an owned hidden desktop'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$id='views-'+[guid]::NewGuid().ToString('N')
$settingsPath='Software\RustExplorer\OptionsTests\'+$id
$env:RE_OPTIONS_TEST_ID=$id
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
$fixture=Join-Path $out $id
[void][IO.Directory]::CreateDirectory($fixture)
$checks=[Collections.Generic.List[object]]::new()
$measurements=[Collections.Generic.List[object]]::new()
$windows=[Collections.Generic.List[intptr]]::new()
$runs=[Collections.Generic.List[Diagnostics.Process]]::new()
$h=[intptr]::Zero;$sheet=[intptr]::Zero
function Pause-Ui([int]$ms=120){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$test){for($attempt=0;$attempt -lt 80;$attempt++){if(& $test){return $true};Pause-Ui 75};return $false}
function Check([bool]$passed,[string]$name,[string]$detail=''){
 $checks.Add([pscustomobject]@{Check=$name;Passed=$passed;Detail=$detail})
 if(!$passed){throw "FAIL $name $detail"};"PASS $name $detail"
}
function Key([int]$code,[int[]]$mods=@(),[intptr]$window=$h){[UiNative]::Key($window,$code,$mods);Pause-Ui;[UiNative]::ResetKeys($window)}
function Elements([intptr]$window=$h){@([System.Windows.Automation.AutomationElement]::FromHandle($window).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition))}
function Items([intptr]$window=$h){@(Elements $window|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})}
function Item([string]$name,[intptr]$window=$h){Items $window|Where-Object {$_.Current.Name -eq $name}|Select-Object -First 1}
function Checkbox([string]$name){$item=Item $name;if($item){$item.FindFirst([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::CheckBox))}}
function Selected([string]$name){$item=Item $name;$item -and ([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}
function Select-Row([string]$name){$item=Item $name;([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Select();$item.SetFocus();[UiNative]::FocusControl($h);Pause-Ui}
function Navigate([string]$path){Key 76 @(17);Key 65 @(17);[UiNative]::Type($path);Key 13;Pause-Ui 350}
function Start-App {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru;$runs.Add($run)
 $script:started=[intptr]::Zero
 if(!(Wait-Ui {$script:started=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$started -ne [intptr]::Zero})){throw 'Owned app frame missing'}
 $windows.Add($started);[void][UiNative]::MoveWindow($started,0,0,1200,800,$true);[UiNative]::Activate($started)
 $started
}
function Open-Options {
 [UiNative]::Activate($h);$r=[UiNative]::ClientBounds($h)
 [UiNative]::Point($h,$r.Left+712,$r.Top+112,'click')
 if(!(Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}).Count -eq 1})){throw 'More menu missing'}
 Key 35;Key 13
 if(!(Wait-Ui {$script:sheet=[UiNative]::Frame('#32770','Параметры папок — RustExplorer',[UiNative]::Owner($h));$sheet -ne [intptr]::Zero})){throw 'Options missing'}
 [void][ViewOptionsNative]::SendMessageW($sheet,1125,1,0);Pause-Ui
}
function Toggle([int]$index){
 $page=[ViewOptionsNative]::SendMessageW($sheet,1154,1,0)
 $tree=@([UiNative]::Children($page)|Where-Object {[UiNative]::Class($_) -eq 'SysTreeView32'})[0]
 function Walk([intptr]$row){while($row -ne [intptr]::Zero){$row;Walk ([ViewOptionsNative]::SendMessageW($tree,4362,4,$row));$row=[ViewOptionsNative]::SendMessageW($tree,4362,1,$row)}}
 $rows=@(Walk ([ViewOptionsNative]::SendMessageW($tree,4362,0,0)))
 if($rows.Count -ne 33){throw 'Unexpected option tree'}
 [void][ViewOptionsNative]::SendMessageW($tree,4363,9,$rows[$index]);[void][ViewOptionsNative]::SendMessageW($tree,4372,0,$rows[$index])
 [UiNative]::FocusControl($tree);Key 32 @() $sheet
}
function Apply {
 [void][UiNative]::PostMessage($sheet,273,12321,0)
 if(!(Wait-Ui {![ViewOptionsNative]::IsWindowEnabled([ViewOptionsNative]::GetDlgItem($sheet,12321))})){throw 'Apply did not complete'}
 Pause-Ui 200
}
function Close-Options([bool]$ok=$false){[void][UiNative]::PostMessage($sheet,273,$(if($ok){1}else{2}),0);if(!(Wait-Ui {![UiNative]::IsWindow($sheet)})){throw 'Options did not close'};[UiNative]::Activate($h);Pause-Ui 250}
function Saved([int]$index){$key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath);try{([byte[]]$key.GetValue('State'))[16+$index]}finally{$key.Dispose()}}
function Reload-Compact([byte]$value){
 $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath,$true)
 try{$bytes=[byte[]]$key.GetValue('State');$bytes[23]=$value;$key.SetValue('State',$bytes,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
 $message=[ViewOptionsNative]::RegisterWindowMessageW('RustExplorer.Options.Changed.1')
 if(!$message){throw 'Options change message missing'}
 foreach($window in $windows){[void][UiNative]::PostMessage($window,$message,0,0)}
}
function Density([string]$label,[intptr]$window=$h){
 $items=@(Items $window|Where-Object {$_.Current.Name -like 'Document*'})
 $ys=@($items|ForEach-Object {$_.Current.BoundingRectangle.Top}|Sort-Object -Unique)
 $first=$items[0].Current.BoundingRectangle
 $row=[pscustomobject]@{State=$label;Width=$first.Width;Height=$first.Height;RowPitch=$ys[1]-$ys[0];Visible=$items.Count}
 $measurements.Add($row);$row
}
function Check-Point([string]$name,[uint32]$message=514,[int]$modifiers=0){
 $r=(Checkbox $name).Current.BoundingRectangle;$x=[int]($r.Left+$r.Width/2);$y=[int]($r.Top+$r.Height/2)
 [ViewOptionsNative]::Pointer($h,$x,$y,512,$modifiers)
 if($message -eq 514){[ViewOptionsNative]::Pointer($h,$x,$y,513,($modifiers-bor 1))}
 [ViewOptionsNative]::Pointer($h,$x,$y,$message,$modifiers);Pause-Ui
}
function Pink-Pixels([string]$file){
 $item=Item 'APicture.png';if(!$item){throw 'PNG fixture is outside the painted viewport'}
 $r=$item.Current.BoundingRectangle;$frame=[UiNative]::Bounds($h)
 [UiNative]::Capture($h,$file,$false)
 $image=[Drawing.Bitmap]::FromFile($file)
 try{
  $count=0
  for($y=[int]($r.Top-$frame.Top);$y -lt [int]($r.Top-$frame.Top+90);$y++){
   for($x=[int]($r.Left-$frame.Left);$x -lt [int]($r.Right-$frame.Left);$x++){
    $c=$image.GetPixel($x,$y);if($c.R -gt 210 -and $c.G -lt 50 -and $c.B -gt 150){$count++}
   }
  };$count
 }finally{$image.Dispose()}
}
try {
 [byte[]]$record=[Text.Encoding]::ASCII.GetBytes('REOPT001')+[BitConverter]::GetBytes([uint64]65535)+[byte[]]@(0,0,0,1,0,0,0,0,0,0,0,1,0,1,0,1)
 $key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($settingsPath);try{$key.SetValue('State',$record,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
 foreach($i in 0..59){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:00}.txt' -f $i)),'Owned view options fixture')}
 $image=[Drawing.Bitmap]::new(512,512);$graphics=[Drawing.Graphics]::FromImage($image)
 try{$graphics.Clear([Drawing.Color]::FromArgb(255,239,17,181));$image.Save((Join-Path $fixture 'APicture.png'),[Drawing.Imaging.ImageFormat]::Png)}finally{$graphics.Dispose();$image.Dispose()}
 [void][IO.Directory]::CreateDirectory((Join-Path $fixture 'Folder'))
 $h=Start-App;Check (Wait-Ui {Item 'Document00.txt'}) 'initial-listing'
 Key 54 @(17,16)
 $baseline=Density 'standard-details';Check ($baseline.Height -eq 24 -and $baseline.RowPitch -eq 28) 'standard-details-retains-native-spacing'
 Check (!(Checkbox 'Document00.txt')) 'checkboxes-absent-when-disabled'
 Key 50 @(17,16);Pause-Ui 900
 $pink=Pink-Pixels "$out/thumbnails-before.png";Check ($pink -gt 1000) 'thumbnail-renders-before-icons-only' "pink=$pink"
 Key 54 @(17,16)
 Open-Options;Toggle 32;Toggle 13;Toggle 9;Close-Options
 Check ((Saved 7) -eq 0 -and (Saved 8) -eq 0 -and (Saved 9) -eq 0) 'cancel-discards-all-three-drafts'
 $density=Density 'cancel-standard';Check ($density.RowPitch -eq 28 -and !(Checkbox 'Document00.txt')) 'cancel-keeps-renderer-and-uia'
 Select-Row 'Document01.txt'
 $first=$h;$second=Start-App;$h=$first
 Key 84 @(17);Navigate $fixture
 Navigate ('search-ms:query=Document&crumb=location:'+[uri]::EscapeDataString($fixture))
 Check (Wait-Ui {Item 'Document00.txt'}) 'active-search-ready';Key 54 @(17,16)
 Open-Options;Toggle 32;Toggle 13;Toggle 9;Apply
 Check ((Saved 7) -eq 1 -and (Saved 8) -eq 1 -and (Saved 9) -eq 1) 'apply-persists-all-three-working-preferences'
 Toggle 9;Close-Options
 Check ((Saved 9) -eq 1) 'cancel-after-apply-retains-icons-only'
  $density=Density 'compact-search';Check ($density.Height -eq 22 -and $density.RowPitch -eq 21 -and [bool](Checkbox 'Document00.txt')) 'apply-updates-active-search-layout-and-checkboxes'
  Check (Wait-Ui {(Density 'compact-second' $second).RowPitch -eq 21}) 'apply-updates-other-process-density'
 Check ([bool](Elements $second|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox})) 'apply-updates-other-process-checkboxes'
 $enabledProcess=Start-App
 Key 54 @(17,16) $enabledProcess
  Check ((Density 'new-process-compact' $enabledProcess).RowPitch -eq 21 -and [bool](Elements $enabledProcess|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox})) 'new-process-loads-enabled-density-and-checkboxes'
 [UiNative]::Activate($h)
 Key 9 @(17)
  Check (Wait-Ui {(Density 'compact-inactive').RowPitch -eq 21}) 'apply-updates-inactive-listing'
 Check (Selected 'Document01.txt') 'layout-apply-preserves-selected-path'
 $check=Checkbox 'Document02.txt';Check ([bool]$check) 'visible-checkbox-child-exposes-bounds'
 $toggle=[System.Windows.Automation.TogglePattern]$check.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
 Check ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) 'uia-toggle-initially-off'
 $toggle.Toggle();Pause-Ui
 Check ((Selected 'Document01.txt') -and (Selected 'Document02.txt')) 'uia-toggle-adds-without-clearing-existing-selection'
 Check (([System.Windows.Automation.TogglePattern](Checkbox 'Document02.txt').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) 'uia-toggle-state-tracks-selection'
 Check-Point 'Document02.txt'
 Check (!(Selected 'Document02.txt') -and (Selected 'Document01.txt')) 'pointer-checkbox-toggles-without-clearing-group'
 Check-Point 'Document04.txt' 514 4
 Check ((Selected 'Document02.txt') -and (Selected 'Document03.txt') -and (Selected 'Document04.txt') -and !(Selected 'Document01.txt')) 'shift-checkbox-selects-anchor-range'
 Check-Point 'Document03.txt' 514 8
 Check (!(Selected 'Document03.txt') -and (Selected 'Document02.txt') -and (Selected 'Document04.txt')) 'ctrl-checkbox-toggles-one-item'
 $item=Item 'Document02.txt';$item.SetFocus();[UiNative]::FocusControl($h);Key 32
 Check (!(Selected 'Document02.txt') -and (Selected 'Document04.txt')) 'space-toggles-focused-checkbox-without-clearing-group'
 Key 32;Check (Selected 'Document02.txt') 'space-toggles-focused-checkbox-back'
 $r=(Checkbox 'Document02.txt').Current.BoundingRectangle;$x=[int]($r.Left+8);$y=[int]($r.Top+8)
 [ViewOptionsNative]::Pointer($h,$x,$y,513,1);[ViewOptionsNative]::Pointer($h,($x+12),$y,512,1);[ViewOptionsNative]::Pointer($h,$x,$y,514,0);Pause-Ui
 Check (Selected 'Document02.txt') 'checkbox-threshold-cancels-toggle-without-starting-drag'
 [ViewOptionsNative]::Pointer($h,$x,$y,513,1);Key 27
 Check (Selected 'Document02.txt') 'escape-cancels-checkbox-press'
 [ViewOptionsNative]::Pointer($h,$x,$y,515,1);[ViewOptionsNative]::Pointer($h,$x,$y,514,0);Pause-Ui
 Check (!(Selected 'Document02.txt') -and [UiNative]::Class([UiNative]::Focus($h)) -ne 'Edit') 'checkbox-double-click-toggles-without-opening-or-renaming'
 Select-Row 'Document00.txt';Key 113
 Check ([UiNative]::Class([UiNative]::Focus($h)) -eq 'Edit') 'rename-opens-with-checkboxes'
 $edit=[UiNative]::Focus($h);$er=[UiNative]::Bounds($edit);$cr=(Checkbox 'Document00.txt').Current.BoundingRectangle
 Check ($er.Left -gt $cr.Right -and [UiNative]::EditValue($edit) -eq 'Document00.txt') 'rename-starts-after-checkbox-gutter-and-keeps-real-name'
 Key 27
 [UiNative]::Capture($h,"$out/compact-checkboxes.png",$false)
 $r=(Checkbox 'Document00.txt').Current.BoundingRectangle;$x=[int]($r.Left+8);$y=[int]($r.Top+8)
 $capturedToggle=[System.Windows.Automation.TogglePattern](Checkbox 'Document00.txt').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
 [ViewOptionsNative]::Pointer($h,$x,$y,513,1)
 $rejected=$false;try{$capturedToggle.Toggle()}catch{$rejected=$true}
 Check ($rejected -and (Selected 'Document00.txt')) 'uia-toggle-is-rejected-during-captured-checkbox-gesture'
 Reload-Compact 0
 [IO.File]::WriteAllText((Join-Path $fixture 'AInserted.txt'),'Owned queued checkbox update')
 Pause-Ui 350
  Check ((Density 'captured-compact').RowPitch -eq 21 -and !(Item 'AInserted.txt')) 'checkbox-capture-freezes-options-and-listing-generations'
 [ViewOptionsNative]::Pointer($h,$x,$y,514,0);Pause-Ui
 Check (Wait-Ui {(Density 'released-standard').RowPitch -eq 28 -and [bool](Item 'AInserted.txt')}) 'checkbox-release-drains-options-and-listing-generations'
 Check (!(Selected 'Document00.txt') -and !(Selected 'AInserted.txt')) 'checkbox-release-toggles-original-path-before-listing-insert'
 Reload-Compact 1
  Check (Wait-Ui {(Density 'reloaded-compact').RowPitch -eq 21}) 'external-compact-reload-restores-density'
 foreach($shortcut in 1,2,3,4,5,6,7,8){
  Key (48+$shortcut) @(17,16)
  $check=Checkbox 'Document00.txt';$item=Item 'Document00.txt'
   $r=$check.Current.BoundingRectangle;$ir=$item.Current.BoundingRectangle
   Check ($r.Width -gt 0 -and $r.Height -gt 0 -and $ir.Contains($r)) "checkbox-visible-inside-mode-$shortcut"
   if($shortcut -in 4,5,6){
    # Paired Explorer measurement: compact-20261217T042112/analysis/pairs.csv.
    # Native item height and origin pitch are separate, including Details overlap.
    $density=Density "native-compact-mode-$shortcut"
    $nativeHeight=if($shortcut -eq 6){22}else{20}
    Check ($density.Height -eq $nativeHeight -and $density.RowPitch -eq 21) "compact-mode-$shortcut-matches-measured-native-height-and-pitch"
   }
 }
 Key 50 @(17,16);Pause-Ui 800
 $pink=Pink-Pixels "$out/icons-only.png";Check ($pink -lt 100) 'icons-only-replaces-cached-thumbnail-with-type-icon' "pink=$pink"
 Check (@(Get-Content $env:RE_DIAGNOSTICS|Where-Object {$_ -match 'Files media extract: generation=1 thumbnail=True'}).Count -eq 0) 'icons-only-worker-never-requests-thumbnail-generation'
 Open-Options;Close-Options $true
 Check ((Saved 7) -eq 1 -and (Saved 8) -eq 1 -and (Saved 9) -eq 1) 'ok-reopen-preserves-all-three'
 Open-Options;Toggle 9;Apply;Close-Options
 Pause-Ui 800;$pink=Pink-Pixels "$out/thumbnails-restored.png";Check ($pink -gt 1000) 'turning-icons-only-off-rebuilds-thumbnails' "pink=$pink"
 $retiredToggle=[System.Windows.Automation.TogglePattern](Checkbox 'Document00.txt').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
 Open-Options;Toggle 32;Toggle 13;Apply;Close-Options
 Key 54 @(17,16);$density=Density 'standard-restored'
 Check ($density.Height -eq 24 -and $density.RowPitch -eq 28 -and !(Checkbox 'Document00.txt')) 'disable-restores-standard-geometry-and-retires-checkbox-uia'
 $rejected=$false;try{$retiredToggle.Toggle()}catch{$rejected=$true}
 Check $rejected 'disabled-checkbox-provider-cannot-toggle-through-stale-uia-reference'
 $third=Start-App;$h=$third;Key 54 @(17,16)
 $density=Density 'reopened-standard';Check ($density.RowPitch -eq 28 -and !(Checkbox 'Document00.txt')) 'new-process-loads-final-persisted-preferences'
} finally {
 foreach($window in $windows){if([UiNative]::IsWindow($window)){try{[UiNative]::ResetKeys($window)}catch{};foreach($popup in [UiNative]::Popups($window)){[void][UiNative]::PostMessage($popup,16,0,0)};[void][UiNative]::PostMessage($window,16,0,0)}}
 foreach($run in $runs){if(!$run.WaitForExit(3000)){$run.Kill()}}
 $checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 $measurements|Export-Csv "$out/measurements.csv" -NoTypeInformation -Encoding utf8
 [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($settingsPath,$false)
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
 if($key){foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24){$path=[Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24);if($path.StartsWith($fixture.ToLowerInvariant())){Remove-ItemProperty $key.PSPath -Name $name}}}}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
 Remove-Item Env:\RE_OPTIONS_TEST_ID -ErrorAction SilentlyContinue
}
