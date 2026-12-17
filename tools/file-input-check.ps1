$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
$fixture=Join-Path $out ('Input-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..11){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:000}.txt' -f $i)),"Owned rectangle fixture $i")}
$checks=[Collections.Generic.List[object]]::new();$run=$null;$h=[intptr]::Zero
function Pause-Ui([int]$ms=120){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$value,[string]$name,[string]$detail=''){
 $checks.Add([pscustomobject]@{Check=$name;Passed=$value;Detail=$detail})
 if(!$value){throw "$name $detail"};Write-Output "PASS $name $detail"
}
function Items-Ui {
 @([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem})
}
function Item-Ui([string]$name){Items-Ui|Where-Object {$_.Current.Name -eq $name}|Select-Object -First 1}
function Selected-Ui {
 @(Items-Ui|Where-Object {([System.Windows.Automation.SelectionItemPattern]$_.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}|ForEach-Object {$_.Current.Name}|Sort-Object)
}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function Wait-Ui([scriptblock]$condition){for($i=0;$i -lt 80;$i++){if(& $condition){return $true};Pause-Ui 100};$false}
function Drag-Ui([int]$x1,[int]$y1,[int]$x2,[int]$y2,[bool]$release=$true){
 $client=[UiNative]::ClientBounds($h)
 $xy=(($y1-$client.Top) -shl 16) -bor (($x1-$client.Left) -band 65535)
 [void][UiNative]::PostMessage($h,513,1,$xy);Pause-Ui 40
 foreach($step in 1..8){
  $x=[int]($x1+($x2-$x1)*$step/8);$y=[int]($y1+($y2-$y1)*$step/8)
  $xy=(($y-$client.Top) -shl 16) -bor (($x-$client.Left) -band 65535)
  [void][UiNative]::PostMessage($h,512,1,$xy);Pause-Ui 20
 }
 if($release){[void][UiNative]::PostMessage($h,514,0,$xy)}
 Pause-Ui 100
}
function Rectangle-Ui([int[]]$modifiers=@(),[bool]$release=$true){
 $last=(Item-Ui 'Document011.txt').Current.BoundingRectangle
 $seventh=(Item-Ui 'Document007.txt').Current.BoundingRectangle
 $x=[int]$last.Left+70;$start=[int]$last.Bottom+15;$end=[int]$seventh.Top+2
  $client=[UiNative]::ClientBounds($h)
  $flags=0;if($modifiers -contains 17){$flags=$flags -bor 8};if($modifiers -contains 16){$flags=$flags -bor 4}
  $xy=(($start-$client.Top) -shl 16) -bor (($x-$client.Left) -band 65535)
  [void][UiNative]::PostMessage($h,513,($flags -bor 1),$xy);Pause-Ui 40
  foreach($step in 1..8){
   $y=[int]($start+($end-$start)*$step/8)
   $xy=(($y-$client.Top) -shl 16) -bor (($x+110-$client.Left) -band 65535)
   [void][UiNative]::PostMessage($h,512,($flags -bor 1),$xy);Pause-Ui 20
   }
  if($release){[void][UiNative]::PostMessage($h,514,$flags,$xy)}
  Pause-Ui 100
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 Assert-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-file-input-window'
 [void][UiNative]::MoveWindow($h,0,0,1320,850,$true);[UiNative]::Activate($h);Key-Ui 54 @(17,16)
 Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 12}) 'all-owned-fixture-files-visible'
 Rectangle-Ui
 $names=Selected-Ui
 Assert-Ui (($names -join ',') -eq 'Document007.txt,Document008.txt,Document009.txt,Document010.txt,Document011.txt') 'rectangle-selects-exact-intersected-files' ($names -join ',')
 [UiNative]::Capture($h,"$out/rectangle-selected.png",$false)
  Rectangle-Ui @(17)
  $names=Selected-Ui
  [UiNative]::Capture($h,"$out/control-rectangle.png",$false)
  Assert-Ui ($names.Count -eq 0) 'control-rectangle-toggles-touched-files' ($names -join ',')
 $item=Item-Ui 'Document002.txt';$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select();$item.SetFocus();[UiNative]::FocusControl($h)
 Rectangle-Ui @(16)
 Assert-Ui ((Selected-Ui).Count -eq 6 -and (Selected-Ui) -contains 'Document002.txt') 'shift-rectangle-adds-to-existing-selection'
 $bounds=(Item-Ui 'Document009.txt').Current.BoundingRectangle
 [UiNative]::Point($h,[int]$bounds.Left+70,[int]$bounds.Top+10,'press');Pause-Ui 80
 Assert-Ui ((Selected-Ui).Count -eq 6) 'pressing-selected-file-preserves-group-before-drag'
 [UiNative]::Point($h,[int]$bounds.Left+70,[int]$bounds.Top+10,'release');Pause-Ui
 Assert-Ui (((Selected-Ui) -join ',') -eq 'Document009.txt') 'releasing-without-drag-selects-clicked-file'
 Rectangle-Ui @() $false
 Key-Ui 27
 $last=(Item-Ui 'Document011.txt').Current.BoundingRectangle
 [UiNative]::Point($h,[int]$last.Left+200,[int]$last.Bottom+20,'release');Pause-Ui
 Assert-Ui ([UiNative]::Popups($h).Count -eq 0) 'escape-cancels-captured-rectangle-without-opening-files'
 Key-Ui 65 @(17)
   Assert-Ui ((Selected-Ui).Count -eq 12) 'keyboard-selection-works-after-cancelled-gesture'
   [UiNative]::Capture($h,"$out/after-cancel.png",$false)
   Key-Ui 27
   Rectangle-Ui @() $false
   $deferred=Join-Path $fixture 'z-deferred-update.txt'
   [IO.File]::WriteAllText($deferred,'Owned update during a captured selection')
   Pause-Ui 350
   Assert-Ui (@(Items-Ui).Count -eq 12 -and (Selected-Ui).Count -eq 5) 'background-update-keeps-captured-rectangle-and-row-indices-stable'
   $endBounds=(Item-Ui 'Document007.txt').Current.BoundingRectangle
   [UiNative]::Point($h,[int]$endBounds.Left+180,[int]$endBounds.Top+2,'release');Pause-Ui
   Assert-Ui (Wait-Ui {[bool](Item-Ui 'z-deferred-update.txt')}) 'deferred-update-appears-after-pointer-release'
   Assert-Ui ((Selected-Ui).Count -eq 5) 'deferred-update-preserves-selected-file-paths'
   Remove-Item -LiteralPath $deferred
   [void](Wait-Ui {@(Items-Ui).Count -eq 12})
   foreach($mode in @(@{Key=50;Name='large-icons'},@{Key=51;Name='medium-icons'},@{Key=52;Name='small-icons'},@{Key=53;Name='list'},@{Key=55;Name='tiles'})){
   Key-Ui $mode.Key @(17,16);Key-Ui 27
   Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 12}) ("all-files-visible-in-"+$mode.Name)
   $items=@(Items-Ui)
   $bounds=@($items|ForEach-Object {$_.Current.BoundingRectangle})
   $left=[int](($bounds.Left|Measure-Object -Minimum).Minimum)+10
   $right=[int](($bounds.Right|Measure-Object -Maximum).Maximum)-10
   $bottom=[int](($bounds.Bottom|Measure-Object -Maximum).Maximum)+12
   $top=[int](Item-Ui 'Document006.txt').Current.BoundingRectangle.Top+2
   $expected=@($items|Where-Object {$_.Current.BoundingRectangle.Bottom -gt $top -and $_.Current.BoundingRectangle.Top -lt $bottom -and $_.Current.BoundingRectangle.Right -gt $left -and $_.Current.BoundingRectangle.Left -lt $right}|ForEach-Object {$_.Current.Name}|Sort-Object)
   if($bottom -ge ([UiNative]::ClientBounds($h).Bottom-32)){throw "Fixture has no background for $($mode.Name)"}
   [UiNative]::Point($h,$left,$bottom,'press');Pause-Ui 30
   foreach($step in 1..8){[UiNative]::Point($h,[int]($left+($right-$left)*$step/8),[int]($bottom+($top-$bottom)*$step/8));Pause-Ui 20}
   [UiNative]::Point($h,$right,$top,'release');Pause-Ui
   Assert-Ui (((Selected-Ui)-join ',') -eq ($expected-join ',')) ("rectangle-follows-item-geometry-in-"+$mode.Name) ((Selected-Ui)-join ',')
    [UiNative]::Capture($h,"$out/rectangle-$($mode.Name).png",$false)
   }
   foreach($i in 12..179){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:000}.txt' -f $i)),"Owned horizontal rectangle fixture $i")}
   [void][UiNative]::MoveWindow($h,0,0,800,450,$true);Key-Ui 53 @(17,16);Key-Ui 27
   $list=$null;$scroll=$null
   Assert-Ui (Wait-Ui {
    $script:list=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1
    if(!$list){return $false};$script:scroll=[System.Windows.Automation.ScrollPattern]$list.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.Current.HorizontallyScrollable -and !$scroll.Current.VerticallyScrollable
   }) 'list-rectangle-fixture-has-horizontal-scroll'
   $scroll.SetScrollPercent(60,-1);Pause-Ui 250
   $body=$list.Current.BoundingRectangle
   $column=@(Items-Ui|Where-Object {$_.Current.BoundingRectangle.Left -gt $body.Left+20 -and $_.Current.BoundingRectangle.Right -lt $body.Right-20}|Group-Object {$_.Current.BoundingRectangle.Left}|Sort-Object {[double]$_.Name}|Where-Object Count -ge 3|Select-Object -First 1)
   if(!$column.Count){throw 'No complete visible column for horizontal rectangle'}
   $targets=@($column[0].Group|Sort-Object {$_.Current.BoundingRectangle.Top}|Select-Object -First 3)
   $first=$targets[0].Current.BoundingRectangle;$last=$targets[-1].Current.BoundingRectangle
   Drag-Ui ([int]$first.Right+3) ([int]$first.Top+1) ([int]$first.Left+2) ([int]$last.Bottom-1)
   $expected=@($targets|ForEach-Object {$_.Current.Name}|Sort-Object)
   Assert-Ui (((Selected-Ui)-join ',') -eq ($expected-join ',')) 'rectangle-selects-exact-files-after-horizontal-scroll' ((Selected-Ui)-join ',')
   [UiNative]::Capture($h,"$out/rectangle-horizontal.png",$false)
   Key-Ui 27
   $before=$scroll.Current.HorizontalScrollPercent
   Drag-Ui ([int]$first.Right+3) ([int]$first.Top+1) ([int]$body.Right+15) ([int]$last.Bottom-1) $false
   Pause-Ui 350
   Assert-Ui ($scroll.Current.HorizontalScrollPercent -gt $before) 'captured-rectangle-autoscrolls-on-horizontal-axis'
   $client=[UiNative]::ClientBounds($h)
   $xy=(([int]$last.Bottom-1-$client.Top) -shl 16) -bor (([int]$body.Right+15-$client.Left) -band 65535)
   [void][UiNative]::PostMessage($h,514,0,$xy);Pause-Ui 100
   Key-Ui 27;Key-Ui 65 @(17)
   Assert-Ui (@(Selected-Ui).Count -eq @(Items-Ui).Count) 'keyboard-selection-works-after-horizontal-autoscroll'
} finally {
 [UiNative]::ResetKeys($h)
 if($h -ne [intptr]::Zero){[void][UiNative]::PostMessage($h,16,0,0);Pause-Ui 300}
 if($run -and !$run.HasExited){Stop-Process -Id $run.Id -Force}
 $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
