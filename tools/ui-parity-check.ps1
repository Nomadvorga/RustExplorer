$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Components-'+[guid]::NewGuid().ToString('N').Substring(0,8))
[void][IO.Directory]::CreateDirectory($fixture)
[void][IO.Directory]::CreateDirectory((Join-Path $fixture 'Alpha'))
foreach($i in 0..7){[IO.File]::WriteAllText((Join-Path $fixture ('Document {0:00}.txt' -f $i)),"Owned UI validation file $i`r`n")}
$h=[intptr]::Zero
$run=$null
$script:checks=[Collections.Generic.List[object]]::new()
function Pause-Ui([int]$ms=200){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){
 $script:checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail})
 if(!$ok){throw "FAIL: $name $detail"}
 "PASS: $name $detail"
}
function Key-Ui([int]$key,[int[]]$mods=@()){
 [UiNative]::Key($h,$key,$mods);Pause-Ui 240;[UiNative]::ResetKeys($h)
}
function Point-Ui([int]$x,[int]$y,[string]$action='hover'){
 [UiNative]::Point($h,$x,$y,$action)
}
function Tips-Ui {
  @([UiNative]::Popups($h) | Where-Object {[UiNative]::Class($_) -eq 'RustExplorerTooltip'})
}
function Open-Menu([string]$name,[int]$x){
 Point-Ui 500 440;Pause-Ui 100
 Point-Ui $x 112 'click';Pause-Ui 350
 $popup=@([UiNative]::Popups($h) | Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'})
  Assert-Ui ($popup.Count -eq 1) "menu-$name-opens" | Out-Host
 return $popup[0]
}
function Elements-Ui {
 [System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
}
function Items-Ui {
  @(Elements-Ui | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -like 'Document*' -and !$_.Current.IsOffscreen})
}
function Ordered-Items([string]$first){
 for($wait=0;$wait -lt 20;$wait++){
  $ordered=@(Items-Ui | Sort-Object {$_.Current.BoundingRectangle.Top},{$_.Current.BoundingRectangle.Left})
  if($ordered.Count -gt 0 -and $ordered[0].Current.Name -like $first){return $ordered}
  Pause-Ui 100
 }
 return $ordered
}
function Hover-Tip([string]$name,[int]$x,[int]$y,[string]$text){
 Point-Ui 500 440;Pause-Ui 80
 $focus=[UiNative]::Focus($h)
  Point-Ui $x $y
  $tips=@()
  for($wait=0;$wait -lt 12;$wait++){
   Pause-Ui 160
   $tips=@(Tips-Ui)
   if($tips.Count -eq 1){break}
  }
 [UiNative]::Capture($h,"$out/hover-$name.png")
  "Hover $name foreground=$([UiNative]::GetForegroundWindow()) frame=$h popups=$([UiNative]::Popups($h) -join ',') $([UiNative]::PointerState($h))"
 Assert-Ui ($tips.Count -eq 1) "tooltip-$name" "count=$($tips.Count)"
 if($tips.Count -eq 1){
  $title=[UiNative]::Title($tips[0]);$r=[UiNative]::Bounds($tips[0])
  Assert-Ui ($title -like $text) "tooltip-text-$name" $title
  Assert-Ui ($r.Height -eq 31) "tooltip-size-$name" "$r"
 }
 Assert-Ui ([UiNative]::GetForegroundWindow() -eq $h -and [UiNative]::Focus($h) -eq $focus) "tooltip-focus-$name"
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList "`"$fixture`"" -PassThru
 for($i=0;$i -lt 100;$i++){Pause-Ui 100;$h=[UiNative]::Frame('RustExplorerFrame',(Split-Path $fixture -Leaf),$run.Id);if($h -ne [intptr]::Zero){break}}
 Assert-Ui ($h -ne [intptr]::Zero) 'owned-window'
 [void][UiNative]::MoveWindow($h,0,0,1100,732,$true)
  [UiNative]::Activate($h);Point-Ui 500 440 'click';Pause-Ui 900
  Assert-Ui (([UiNative]::Bounds([UiNative]::List($h)).Left-[UiNative]::ClientBounds($h).Left) -eq 197) 'sidebar-native-width'
  [UiNative]::Capture($h,"$out/base.png")
  if(!$env:RE_COMPONENT_FILES_ONLY){
  if([UiNative]::GetForegroundWindow() -eq $h){
 foreach($tip in @(
  @('newtab',270,24,'Добавить новую вкладку (CTRL+T)'),
  @('back-disabled',27,64,'Назад*'),
  @('parent',123,64,'Вверх до*'),
  @('refresh',171,64,'Обновить*'),
  @('new',60,112,'Создание элемента в текущей папке.'),
  @('cut-disabled',142,112,'Вырезать*'),
  @('copy-disabled',190,112,'Копировать*'),
  @('sort',478,112,'Возможности сортировки и группировки.'),
  @('view',618,112,'Параметры макета и просмотра.'),
  @('more',712,112,'Подробнее'),
  @('panel',1040,112,'Отображение или скрытие области сведений*')
 )){Hover-Tip $tip[0] $tip[1] $tip[2] $tip[3]}
  Hover-Tip 'within-button' 712 112 'Подробнее'
  foreach($offset in -2,1,2,-1){Point-Ui (712+$offset) 112;Pause-Ui 100}
  Assert-Ui (@(Tips-Ui).Count -eq 1) 'tooltip-survives-within-button-motion'
  Point-Ui 500 440;Pause-Ui 150
 Assert-Ui (@(Tips-Ui).Count -eq 0) 'tooltip-leave'
 Hover-Tip 'escape' 712 112 'Подробнее';Key-Ui 27
 Assert-Ui (@(Tips-Ui).Count -eq 0) 'tooltip-key-dismiss'
 Hover-Tip 'resize' 712 112 'Подробнее'
 [void][UiNative]::MoveWindow($h,0,0,1000,700,$true);Pause-Ui 160
 Assert-Ui (@(Tips-Ui).Count -eq 0) 'tooltip-resize-dismiss'
 [void][UiNative]::MoveWindow($h,0,0,1100,732,$true);Pause-Ui 200
 Hover-Tip 'menu' 712 112 'Подробнее';Point-Ui 712 112 'click';Pause-Ui 320
 Assert-Ui (@(Tips-Ui).Count -eq 0) 'tooltip-click-dismiss'
 Assert-Ui (@([UiNative]::Popups($h) | Where-Object {[UiNative]::Class($_) -match 'Popup'}).Count -gt 0) 'more-menu-opens'
  [UiNative]::Capture($h,"$out/more-menu.png");Key-Ui 27
 }else{
  'SKIP: foreground tooltip checks on the hidden desktop; the application keeps them disabled while inactive.'
  [void](Open-Menu 'more' 712)
  [UiNative]::Capture($h,"$out/more-menu.png");Key-Ui 27
 }
  foreach($menu in @(@('sort',478,195,234),@('view',618,212,362))){
   $popup=Open-Menu $menu[0] $menu[1]
   $r=[UiNative]::Bounds($popup)
   Assert-Ui ($r.Width -eq $menu[2] -and $r.Height -eq $menu[3]) "menu-$($menu[0])-native-size" "$r"
   [UiNative]::Capture($h,"$out/menu-$($menu[0]).png");Key-Ui 27
  }
  [void](Open-Menu 'sort-name' 478);Key-Ui 36;Key-Ui 13
  [void](Open-Menu 'sort-descending' 478);Key-Ui 36
  foreach($step in 1..5){Key-Ui 40}
  [UiNative]::Capture($h,"$out/sort-descending-keyboard.png")
  Key-Ui 13;Pause-Ui 300
   $ordered=@(Ordered-Items 'Document 07*')
  [UiNative]::Capture($h,"$out/sort-descending.png")
  Assert-Ui ($ordered.Count -gt 0 -and $ordered[0].Current.Name -like 'Document 07*') 'sort-descending-changes-real-order' ($ordered.Current.Name -join ', ')
   [void](Open-Menu 'sort-ascending' 478);Key-Ui 36
   foreach($step in 1..4){Key-Ui 40}
   [UiNative]::Capture($h,"$out/sort-ascending-keyboard.png")
   Key-Ui 13;Pause-Ui 300
   Assert-Ui (@([UiNative]::Popups($h) | Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}).Count -eq 0) 'sort-ascending-menu-closes'
   $ordered=@(Ordered-Items 'Document 00*')
   [UiNative]::Capture($h,"$out/sort-ascending.png")
  Assert-Ui ($ordered.Count -gt 0 -and $ordered[0].Current.Name -like 'Document 00*') 'sort-ascending-restores-real-order' ($ordered.Current.Name -join ', ')
  Key-Ui 53 @(17,16)
  [void](Open-Menu 'view-details' 618);Key-Ui 36
  foreach($step in 1..5){Key-Ui 40}
  Key-Ui 13
  $headers=@(Elements-Ui | Where-Object {$_.Current.ClassName -eq 'UIColumnHeader' -and !$_.Current.IsOffscreen})
  Assert-Ui ($headers.Count -ge 4) 'view-menu-selects-details'
  foreach($view in 1..8){
  Point-Ui 500 440 'click';Key-Ui (48+$view) @(17,16);Pause-Ui 260
  $items=@(Items-Ui)
  $headers=@(Elements-Ui | Where-Object {$_.Current.ClassName -eq 'UIColumnHeader' -and !$_.Current.IsOffscreen})
  $bounds=if($items.Count){$items[0].Current.BoundingRectangle.ToString()}else{''}
  Assert-Ui ($items.Count -gt 0) "view-$view-items" "visible=$($items.Count) first=$bounds headers=$($headers.Count)"
  if($view -eq 6){Assert-Ui ($headers.Count -ge 4) 'details-columns'}
  [UiNative]::Capture($h,"$out/view-$view.png")
 }
  Key-Ui 54 @(17,16);Pause-Ui 220
  $bodyBefore=[UiNative]::Bounds([UiNative]::List($h))
  foreach($command in @(@('details',@(18,16)),@('preview',@(18)))){
   Key-Ui 80 $command[1];Pause-Ui 350
   [UiNative]::Capture($h,"$out/panel-$($command[0]).png")
   $bodyPanel=[UiNative]::Bounds([UiNative]::List($h))
   Assert-Ui ($bodyBefore.Width-$bodyPanel.Width -eq 290) "panel-$($command[0])-opens" "before=$bodyBefore after=$bodyPanel"
   Key-Ui 80 $command[1]
   Assert-Ui ([UiNative]::Bounds([UiNative]::List($h)).Width -eq $bodyBefore.Width) "panel-$($command[0])-closes"
 }
 Key-Ui 84 @(17);Pause-Ui 400
  Assert-Ui ([UiNative]::IsWindow($h)) 'new-tab'
  [UiNative]::Capture($h,"$out/tabs-two.png")
  $homeTitle=[UiNative]::Title($h)
  Point-Ui 123 64 'click';Pause-Ui 250
  Assert-Ui ([UiNative]::Title($h) -eq $homeTitle) 'home-up-click-stays-home'
  Key-Ui 38 @(18)
  Assert-Ui ([UiNative]::Title($h) -eq $homeTitle) 'home-up-shortcut-stays-home'
  [UiNative]::Capture($h,"$out/home-up-disabled.png")
 Key-Ui 9 @(17,16);Pause-Ui 200
 Assert-Ui ([UiNative]::Title($h) -like '*Components-*') 'previous-tab'
 Key-Ui 9 @(17);Key-Ui 87 @(17);Pause-Ui 200
  Assert-Ui ([UiNative]::Title($h) -like '*Components-*') 'close-tab-restores-folder'
  }
  $items=@(Items-Ui);$first=$items | Where-Object {$_.Current.Name -like 'Document 00*'} | Select-Object -First 1
  Assert-Ui ($null -ne $first) 'fixture-file-visible'
  $select=$first.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
   $select.Select()
   [UiNative]::FocusControl([UiNative]::List($h));Pause-Ui 200
   $first.SetFocus();Pause-Ui 150
   Assert-Ui ($select.Current.IsSelected) 'rename-target-selected'
   Assert-Ui ($first.Current.HasKeyboardFocus) 'rename-target-focused'
 Key-Ui 113;Pause-Ui 250
 $edits=@(Elements-Ui | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit -and !$_.Current.IsOffscreen})
 Assert-Ui ($edits.Count -gt 0) 'rename-editor'
   $focused=[UiNative]::Focus($h)
   Assert-Ui ([UiNative]::Class($focused) -eq 'Edit') 'rename-editor-focused'
   $renameText=[UiNative]::EditValue($focused)
   Assert-Ui ($renameText -like 'Document 00*') 'rename-editor-target' $renameText
   [UiNative]::EditText($focused,'Renamed.txt')
  Pause-Ui 150
  [UiNative]::Capture($h,"$out/rename-edit.png")
  if(!(Test-Path -LiteralPath (Join-Path $fixture 'Renamed.txt') -PathType Leaf)){Key-Ui 13}
  for($wait=0;$wait -lt 30 -and !(Test-Path -LiteralPath (Join-Path $fixture 'Renamed.txt'));$wait++){Pause-Ui 100}
  Assert-Ui (Test-Path -LiteralPath (Join-Path $fixture 'Renamed.txt') -PathType Leaf) 'rename-updates-filesystem'
 Assert-Ui (!(Test-Path -LiteralPath (Join-Path $fixture 'Document 00.txt'))) 'rename-removes-old-name'
  Key-Ui 78 @(17,16);Pause-Ui 500;Key-Ui 27
  Assert-Ui (Test-Path -LiteralPath (Join-Path $fixture 'Новая папка') -PathType Container) 'new-folder-updates-filesystem'
   Point-Ui 712 112 'click';Pause-Ui 350
   [UiNative]::Capture($h,"$out/more-with-undo.png")
   # The immediately preceding file operation created only this owned folder.
   # At this width Undo is the first row; invoke it through the actual menu.
   Key-Ui 36;Key-Ui 13
   for($wait=0;$wait -lt 20 -and (Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'));$wait++){Pause-Ui 100}
   Assert-Ui (!(Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'))) 'menu-undo-removes-owned-folder'
    Assert-Ui (Test-Path -LiteralPath (Join-Path $fixture 'Renamed.txt')) 'menu-undo-preserves-earlier-rename'
    Key-Ui 78 @(17,16);Pause-Ui 500;Key-Ui 27
    Assert-Ui (Test-Path -LiteralPath (Join-Path $fixture 'Новая папка') -PathType Container) 'new-folder-before-keyboard-undo'
    Key-Ui 90 @(17)
    for($wait=0;$wait -lt 20 -and (Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'));$wait++){Pause-Ui 100}
    Assert-Ui (!(Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'))) 'keyboard-undo-removes-owned-folder'
 foreach($width in 800,920,1320){
  [void][UiNative]::MoveWindow($h,0,0,$width,620,$true);Pause-Ui 200
  [UiNative]::Capture($h,"$out/width-$width.png")
  Assert-Ui ([UiNative]::ClientBounds($h).Width -eq $width) "resize-$width"
 }
} finally {
  if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::Capture($h,"$out/final.png")}
  if(Test-Path -LiteralPath $fixture){Get-ChildItem -LiteralPath $fixture | Select-Object Name,Length | Export-Csv "$out/fixture-state.csv" -NoTypeInformation -Encoding utf8}
 $script:checks | Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(2500)){$run.Kill()}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
"PASS: $($script:checks.Count) component checks"
