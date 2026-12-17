param(
 [string]$Reference='C:\Users\PC\RustExplorer-References\parity-20261217\zoom\native-all',
 [switch]$StrictGeometry=$true,
 [int]$Delay=100
)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'Run through ui-isolated.ps1 on a hidden test desktop'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$referenceRows=Import-Csv -LiteralPath "$Reference/measurements.csv"
if(!$referenceRows.Count){throw 'The reference must contain genuine Explorer measurements'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory("$out/frames")
$fixture=Join-Path $out ('Zoom-'+[guid]::NewGuid().ToString('N'))
$second=Join-Path $out ('ZoomOther-'+[guid]::NewGuid().ToString('N'))
foreach($path in $fixture,$second){
 [void][IO.Directory]::CreateDirectory($path)
 foreach($i in 0..1){[void][IO.Directory]::CreateDirectory((Join-Path $path ('A{0:00}' -f $i)))}
 $bitmap=[Drawing.Bitmap]::new(512,512);$graphics=[Drawing.Graphics]::FromImage($bitmap)
 try{$graphics.Clear([Drawing.Color]::FromArgb(255,239,17,181));$bitmap.Save((Join-Path $path 'B00.png'),[Drawing.Imaging.ImageFormat]::Png)}finally{$graphics.Dispose();$bitmap.Dispose()}
 foreach($i in 0..47){[IO.File]::WriteAllText((Join-Path $path ('Document{0:00}.txt' -f $i)),'Owned Explorer zoom fixture')}
}
$checks=[Collections.Generic.List[object]]::new();$rows=[Collections.Generic.List[object]]::new();$screens=[Collections.Generic.HashSet[string]]::new()
$h=[intptr]::Zero;$run=$null
function Rect-Ui($r){[pscustomobject]@{X=$r.X;Y=$r.Y;Width=$r.Width;Height=$r.Height}}
function Pause-Ui([int]$ms=$Delay){Start-Sleep -Milliseconds $ms}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function Check-Ui([bool]$passed,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$passed;Detail=$detail});if(!$passed){throw "FAIL $name $detail"}}
function Setting-Ui([string]$path=$fixture){
 if(!(Test-Path 'HKCU:\Software\RustExplorer\FolderViews')){return $null}
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews'
 foreach($name in $key.GetValueNames()){
  $bytes=$key.GetValue($name)
  if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24) -eq $path.ToLowerInvariant().TrimEnd('\')){return [pscustomobject]@{Name=$name;Mode=[BitConverter]::ToInt32($bytes,8);Size=[BitConverter]::ToInt32($bytes,12)}}
 }
}
function Elements-Ui {[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)}
function List-Ui {Elements-Ui|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1}
function Start-Ui([string]$path){
 $script:run=Start-Process $env:RE_EXE -ArgumentList ('"'+$path+'"') -PassThru
 for($wait=0;$wait -lt 100;$wait++){Pause-Ui 100;$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);if($h -ne [intptr]::Zero){break}}
 if(!$h){throw 'Owned RustExplorer frame missing'}
 [void][UiNative]::MoveWindow($h,0,0,1116,740,$true);[UiNative]::Activate($h);Pause-Ui 1000
 $list=List-Ui;$rect=$list.Current.BoundingRectangle;$frame=[UiNative]::Bounds($h)
 [void][UiNative]::MoveWindow($h,0,0,($frame.Width+[int]$referenceRows[0].ListWidth-[int]$rect.Width),($frame.Height+[int]$referenceRows[0].ListHeight-[int]$rect.Height),$true);Pause-Ui 300
}
function Stop-Ui {
 if($h -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()};$script:h=[intptr]::Zero;$script:run=$null
}
function Wheel-Ui([int]$delta){
 $r=(List-Ui).Current.BoundingRectangle
 [void][UiNative]::PostMessage($h,522,(($delta-shl 16)-bor 8),((([int]$r.Top+200)-shl 16)-bor ([int]$r.Left+300)))
 Pause-Ui
}
function Navigate-Ui([string]$path){Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($path);Key-Ui 13;Pause-Ui 600}
try {
 Start-Ui $fixture
 foreach($referenceRow in $referenceRows){
  if([int]$referenceRow.Step -eq 0){Key-Ui (48+[int]$referenceRow.Shortcut) @(17,16)}else{Wheel-Ui $(if($referenceRow.Direction -eq 'up'){120}else{-120})}
  $setting=Setting-Ui
  Check-Ui ($setting.Mode -eq [int]$referenceRow.Mode -and $setting.Size -eq [int]$referenceRow.Size) "native-transition-$($referenceRow.Number)" "shortcut=$($referenceRow.Shortcut) $($referenceRow.Direction) step=$($referenceRow.Step) expected=$($referenceRow.State) actual=$($setting.Mode)-$($setting.Size)"
  $all=Elements-Ui;$list=$all|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1
  $items=@($all|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})
  $first=$items|Where-Object {$_.Current.Name -eq 'A00'}|Select-Object -First 1
  if(!$first){throw 'First fixture folder missing from view'}
  $r=$first.Current.BoundingRectangle;$lr=$list.Current.BoundingRectangle
  $columns=@($items|ForEach-Object {$_.Current.BoundingRectangle.X}|Sort-Object -Unique);$lines=@($items|ForEach-Object {$_.Current.BoundingRectangle.Y}|Sort-Object -Unique)
  $columnPitch=if($columns.Count -gt 1){$columns[1]-$columns[0]}else{0};$rowPitch=if($lines.Count -gt 1){$lines[1]-$lines[0]}else{0}
  # The first native List capture enumerated only its first column. The same
  # fixture's supplementary native width probes measured150px at all three widths.
  $nativeColumnPitch=if([int]$referenceRow.Mode -eq 3 -and [double]$referenceRow.ColumnPitch -eq 0){150}else{[double]$referenceRow.ColumnPitch}
  $row=[pscustomobject]@{Number=$referenceRow.Number;Shortcut=$referenceRow.Shortcut;Direction=$referenceRow.Direction;Step=$referenceRow.Step;Mode=$setting.Mode;Size=$setting.Size;State=$referenceRow.State;ItemWidth=$r.Width;ItemHeight=$r.Height;ColumnPitch=$columnPitch;RowPitch=$rowPitch;OffsetX=$r.X-$lr.X;OffsetY=$r.Y-$lr.Y;WidthDifference=$r.Width-[double]$referenceRow.ItemWidth;HeightDifference=$r.Height-[double]$referenceRow.ItemHeight;ColumnDifference=$columnPitch-$nativeColumnPitch;RowDifference=$rowPitch-[double]$referenceRow.RowPitch}
  $rows.Add($row)
  if($StrictGeometry){Check-Ui ([Math]::Abs($row.WidthDifference) -le 1 -and [Math]::Abs($row.HeightDifference) -le 1 -and [Math]::Abs($row.ColumnDifference) -le 1 -and [Math]::Abs($row.RowDifference) -le 1) "native-geometry-$($referenceRow.Number)" ($row|ConvertTo-Json -Compress)}
  if($screens.Add($referenceRow.State)){
   $itemData=@($items|ForEach-Object{[pscustomobject]@{Name=$_.Current.Name;Rect=(Rect-Ui $_.Current.BoundingRectangle)}})
   [pscustomobject]@{State=$referenceRow.State;Frame=(Rect-Ui ([UiNative]::Bounds($h)));List=(Rect-Ui $lr);Items=$itemData}|ConvertTo-Json -Depth 7|Set-Content "$out/$($referenceRow.State)-geometry.json" -Encoding utf8
   $native=Get-Content -Raw "$Reference/$($referenceRow.State)-geometry.json"|ConvertFrom-Json
   $maxError=0.
   foreach($item in $itemData){
    $expected=$native.Items|Where-Object {$_.Name -eq $item.Name -and $_.Rect.Width -gt 0 -and $_.Rect.Height -gt 0}|Select-Object -First 1
    if(!$expected){continue}
    # RustExplorer's UIA provider clips partially visible items to the viewport;
    # Explorer exposes their full selection rectangle. Compare their visible bounds.
    $left=[Math]::Max($expected.Rect.X,$native.List.X);$top=[Math]::Max($expected.Rect.Y,$native.List.Y)
    $right=[Math]::Min($expected.Rect.X+$expected.Rect.Width,$native.List.X+$native.List.Width)
    $bottom=[Math]::Min($expected.Rect.Y+$expected.Rect.Height,$native.List.Y+$native.List.Height)
    $differences=@((($item.Rect.X-$lr.X)-($left-$native.List.X)),(($item.Rect.Y-$lr.Y)-($top-$native.List.Y)),($item.Rect.Width-($right-$left)),($item.Rect.Height-($bottom-$top)))
    foreach($difference in $differences){$maxError=[Math]::Max($maxError,[Math]::Abs($difference))}
   }
   if($StrictGeometry){Check-Ui ($maxError -le 1) "native-all-visible-item-bounds-$($referenceRow.State)" "maximum coordinate/size difference=$maxError"}
   Pause-Ui 250;[UiNative]::Capture($h,"$out/frames/$($referenceRow.State).png",$false)
  }
 }
 foreach($delta in 0,1,60,120,240,360,-1,-60,-120,-240,-360){
  Key-Ui 50 @(17,16);Wheel-Ui $delta;$setting=Setting-Ui;$expected=if($delta -gt 0){102}else{89}
  Check-Ui ($setting.Mode -eq 1 -and $setting.Size -eq $expected) "native-message-delta-$delta" "size=$($setting.Size) expected=$expected"
 }
 Key-Ui 50 @(17,16);Wheel-Ui 60;Wheel-Ui 60;$setting=Setting-Ui
 Check-Ui ($setting.Size -eq 110) 'two-half-detents-follow-two-native-messages'
  Key-Ui 51 @(17,16);Wheel-Ui -120
  Check-Ui ((Setting-Ui).Size -eq 44) 'medium-preset-down-skips-47'
  $frame=[UiNative]::Bounds($h)
   # A short viewport forces several columns even at the frame's minimum width.
   [void][UiNative]::MoveWindow($h,0,0,800,450,$true)
   Key-Ui 53 @(17,16)
   $scroll=[System.Windows.Automation.ScrollPattern](List-Ui).GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
   [UiNative]::Capture($h,"$out/frames/list-horizontal-start.png",$false)
   $axis="horizontal=$($scroll.Current.HorizontallyScrollable) vertical=$($scroll.Current.VerticallyScrollable) x=$($scroll.Current.HorizontalScrollPercent) y=$($scroll.Current.VerticalScrollPercent) bounds=$((List-Ui).Current.BoundingRectangle)"
   Check-Ui ($scroll.Current.HorizontallyScrollable -and !$scroll.Current.VerticallyScrollable -and $scroll.Current.VerticalScrollPercent -eq -1) 'list-exposes-only-horizontal-scroll-axis' $axis
  $scroll.SetScrollPercent(0,-1);Pause-Ui
  $scroll.Scroll([System.Windows.Automation.ScrollAmount]::SmallIncrement,[System.Windows.Automation.ScrollAmount]::NoAmount);Pause-Ui
  Check-Ui ($scroll.Current.HorizontalScrollPercent -gt 0) 'list-uia-horizontal-scroll-moves-items'
  $scroll.SetScrollPercent(100,-1);Pause-Ui
  Check-Ui ([Math]::Abs($scroll.Current.HorizontalScrollPercent-100) -lt 0.001 -and [bool](Elements-Ui|Where-Object {$_.Current.Name -eq 'Document47.txt'})) 'list-horizontal-end-reveals-last-file'
  Key-Ui 36
  $first=(Elements-Ui|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq 'A00'}|Select-Object -First 1).Current.BoundingRectangle
  Key-Ui 40
  $secondItem=(Elements-Ui|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq 'A01'}|Select-Object -First 1)
  Check-Ui ($secondItem -and $secondItem.Current.BoundingRectangle.X -eq $first.X -and $secondItem.Current.BoundingRectangle.Y -gt $first.Y -and ([System.Windows.Automation.SelectionItemPattern]$secondItem.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected) 'list-down-key-follows-column-order'
  Key-Ui 36;Key-Ui 39
  $nextColumn=Elements-Ui|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and ([System.Windows.Automation.SelectionItemPattern]$_.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}|Select-Object -First 1
  Check-Ui ($nextColumn -and $nextColumn.Current.BoundingRectangle.X -gt $first.X -and $nextColumn.Current.BoundingRectangle.Y -eq $first.Y) 'list-right-key-follows-next-column'
  Key-Ui 36
  $listRect=(List-Ui).Current.BoundingRectangle
  [void][UiNative]::PostMessage($h,522,(-120-shl 16),((([int]$listRect.Top+200)-shl 16)-bor ([int]$listRect.Left+150)))
  Pause-Ui
  $immediate=$scroll.Current.HorizontalScrollPercent;Pause-Ui 220
  Check-Ui ($immediate -gt 0 -and [Math]::Abs($scroll.Current.HorizontalScrollPercent-$immediate) -lt 0.00001) 'list-wheel-scrolls-horizontally-without-delayed-motion'
  [UiNative]::Capture($h,"$out/frames/list-horizontal-scroll.png",$false)
  [void][UiNative]::MoveWindow($h,0,0,$frame.Width,$frame.Height,$true);Pause-Ui
  Key-Ui 50 @(17,16);Wheel-Ui 120;$large=Setting-Ui
 Navigate-Ui $second;Key-Ui 52 @(17,16);Wheel-Ui 120;$small=Setting-Ui $second
 Check-Ui ($large.Mode -eq 1 -and $large.Size -eq 102 -and $small.Mode -eq 2 -and $small.Size -eq 18) 'separate-folder-independent-intermediate-stops'
 Navigate-Ui $fixture;$returned=Setting-Ui
 Check-Ui ($returned.Mode -eq $large.Mode -and $returned.Size -eq $large.Size) 'navigation-restores-intermediate-zoom'
 Stop-Ui;Start-Ui $fixture
 $r=(Elements-Ui|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq 'A00'}|Select-Object -First 1).Current.BoundingRectangle
 Check-Ui ([Math]::Abs($r.Width-111) -le 1 -and [Math]::Abs($r.Height-122) -le 1) 'restart-restores-real-intermediate-geometry' "$r"
 Navigate-Ui $second;Wheel-Ui -120
 Check-Ui ((Setting-Ui $second).Mode -eq 2 -and (Setting-Ui $second).Size -eq 17) 'restart-restores-small-intermediate-before-reverse-zoom'
 "PASS $($checks.Count) zoom parity and persistence checks; $($screens.Count) screenshots"
} finally {
 Stop-Ui
 $checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 $rows|Export-Csv "$out/comparison.csv" -NoTypeInformation -Encoding utf8
 foreach($path in $fixture,$second){$entry=Setting-Ui $path;if($entry){Remove-ItemProperty 'HKCU:\Software\RustExplorer\FolderViews' -Name $entry.Name}}
}
