param([int]$Limit=1000)
if($env:RE_UI_LIMIT){$Limit=[int]$env:RE_UI_LIMIT}
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
if(!$out){throw 'RE_UI_OUT is required'}
[void][IO.Directory]::CreateDirectory("$out/frames")
$fixture=Join-Path $out 'Components'
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..47){[IO.File]::WriteAllText((Join-Path $fixture ('Document {0:00}.txt' -f $i)),"Reference document $i`r`nA real file for Explorer UI validation.`r`n")}
foreach($name in 'Alpha','Beta','Gamma','Long folder name for breadcrumb and clipped labels'){
 [void][IO.Directory]::CreateDirectory((Join-Path $fixture $name))
}
[IO.File]::WriteAllText((Join-Path $fixture 'Отчёт с длинным именем — проверка Unicode.txt'),'Тестовый файл')
$script:rows=[Collections.Generic.List[object]]::new()
$script:hashes=[Collections.Generic.HashSet[string]]::new()
if($env:RE_UI_RESUME -eq '1' -and (Test-Path -LiteralPath "$out/index.csv")){
 foreach($existing in Import-Csv -LiteralPath "$out/index.csv"){
  # These names described the intended state; availability is visible in the
  # reference itself and can depend on a restored Shell selection.
  $existing.State=$existing.State -replace '-disabled$','-availability'
  $script:rows.Add($existing)
  [void]$script:hashes.Add($existing.SHA256)
 }
}
$script:attempt=0
$script:skipped=0
$h=[intptr]::Zero
$condition=[System.Windows.Automation.Condition]::TrueCondition
function Pause-Ui([int]$ms=180){Start-Sleep -Milliseconds $ms}
function Key-Ui([int]$key,[int[]]$mods=@()){
 [UiNative]::Key($h,$key,$mods);Pause-Ui 140
}
function Elements-Ui {
 if($h -eq [intptr]::Zero){throw "Missing window in Elements-Ui: $((Get-PSCallStack | Out-String).Trim())"}
 [System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Button-Ui([string]$id,[string]$name='') {
 Elements-Ui | Where-Object {(!$_.Current.IsOffscreen) -and (($_.Current.AutomationId -eq $id -and $id) -or ($name -and $_.Current.Name -like $name))} | Select-Object -First 1
}
function Point-Ui([double]$x,[double]$y,[string]$action='hover'){
 [UiNative]::Point($h,[int]$x,[int]$y,$action)
}
function Hover-Ui($element,[int]$delay=720){
 if(!$element){return $false}
 $r=$element.Current.BoundingRectangle
 if($r.Width -lt 2 -or $r.Height -lt 2){return $false}
 Point-Ui 460 360;Pause-Ui 40
 Point-Ui ($r.Left+$r.Width/2) ($r.Top+$r.Height/2)
 Pause-Ui $delay
 return $true
}
function Invoke-Ui($element){
 if(!$element -or !$element.Current.IsEnabled){return $false}
 $pattern=$null
 if($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)){$pattern.Invoke();Pause-Ui 220;return $true}
 if(Hover-Ui $element 30){$r=$element.Current.BoundingRectangle;Point-Ui ($r.Left+$r.Width/2) ($r.Top+$r.Height/2) 'click';Pause-Ui 220;return $true}
 return $false
}
function Save-Ui([string]$category,[string]$state,[string]$action){
 if($script:rows.Count -ge $Limit){return}
 $script:attempt++
 $file='frames/{0:0000}-{1}-{2}.png' -f ($script:rows.Count+1),$category,($state -replace '[^\w-]','-')
 [UiNative]::Capture($h,(Join-Path $out $file))
 $hash=(Get-FileHash -LiteralPath (Join-Path $out $file) -Algorithm SHA256).Hash
 if(!$script:hashes.Add($hash)){
  Remove-Item -LiteralPath (Join-Path $out $file)
  $script:skipped++;return
 }
 $client=[UiNative]::ClientBounds($h)
 $script:rows.Add([pscustomobject]@{Number=$script:rows.Count+1;Category=$category;State=$state;Action=$action;Width=$client.Width;Height=$client.Height;File=$file;SHA256=$hash;Popups=([UiNative]::Popups($h).Count);Desktop=[UiNative]::Desktop()})
 if($script:rows.Count % 25 -eq 0){
  $script:rows | Export-Csv "$out/index.csv" -NoTypeInformation -Encoding utf8
  "Captured $($script:rows.Count)/$Limit unique references; duplicate frames skipped=$script:skipped"
 }
}
function Menu-Ui([string]$id,[string]$name,[string]$label){
 Key-Ui 27
 $button=Button-Ui $id $name
 if(!(Invoke-Ui $button)){return}
 Point-Ui 460 360;Pause-Ui 220
 if([UiNative]::Popups($h).Count -eq 0){return}
 Save-Ui 'menu' "$label-open" "Invoke $id $name"
 foreach($step in 1..6){
  Key-Ui 40
  Save-Ui 'menu-keyboard' "$label-row-$step" 'Down arrow, no command execution'
 }
 Key-Ui 27
}
try {
 $run=Start-Process "$env:WINDIR/explorer.exe" -ArgumentList "/separate,/n,`"$fixture`"" -PassThru
 for($i=0;$i -lt 100;$i++){Pause-Ui 100;$h=[UiNative]::Frame('CabinetWClass','Components');if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'Explorer fixture window was not created on the isolated desktop'}
 "Explorer frame acquired: $h on $([UiNative]::Desktop())"
 [UiNative]::Activate($h)
 $sizes=foreach($width in 800,920,1040,1160,1320,1480){foreach($height in 540,620,720,840){@{Width=$width;Height=$height}}}
  foreach($size in $sizes){
  "Beginning size $($size.Width)x$($size.Height), frame=$h"
   if($script:rows.Count -ge $Limit){break}
   if($env:RE_UI_MIN_WIDTH -and $size.Width -lt [int]$env:RE_UI_MIN_WIDTH){continue}
  Key-Ui 27
  [void][UiNative]::MoveWindow($h,0,0,$size.Width+16,$size.Height+8,$true);Pause-Ui 350
  # The tab sequence below restores this original fixture tab after every group.
  Key-Ui 54 @(17,16)
  Point-Ui ($size.Width-120) ($size.Height-60) 'click';Pause-Ui 120
  Save-Ui 'layout' 'details-idle' 'Detailed view, no selection'
  $buttons=@(
   @('AddButton','Добавить новую вкладку*','new-tab'),
   @('CloseButton','Закрыть вкладку*','close-tab'),
   @('','Вверх до*','parent'),
   @('','Обновить *','refresh'),
   @('NewItemButton','Создать*','new'),
   @('CutButton','Вырезать*','cut-availability'),
   @('CopyButton','Копировать*','copy-availability'),
   @('PasteButton','Вставить*','paste'),
   @('RenameButton','Переименовать*','rename-availability'),
   @('ShareButton','Поделиться*','share-availability'),
   @('DeleteButton','Удалить*','delete-availability'),
   @('SortAndGroupButton','Сортировать*','sort'),
   @('ViewButton','Просмотреть*','view'),
   @('MoreButton','Подробнее*','more'),
   @('DetailsPaneToggleButton','Сведения*','details'),
   @('','Свернуть','minimize'),@('','Развернуть','maximize'),@('','Закрыть','close-window')
  )
  foreach($b in $buttons){
   if(Hover-Ui (Button-Ui $b[0] $b[1])){Save-Ui 'hover-tooltip' $b[2] "Move pointer to $($b[0]) $($b[1]); wait 720 ms"}
  }
  foreach($point in @(@('address',400,64),@('search',($size.Width-90),64),@('column-name',290,148),@('column-date',540,148),@('folder',280,180),@('file',290,292),@('sidebar',94,150),@('sidebar-arrow',25,565),@('status-details',($size.Width-40),($size.Height-12)),@('status-icons',($size.Width-15),($size.Height-12)))){
   Point-Ui 460 360;Pause-Ui 35;Point-Ui ([int]$point[1]+8) $point[2];Pause-Ui 220
   Save-Ui 'hover' $point[0] "Move pointer to client $($point[1]),$($point[2])"
  }
  foreach($menu in @(@('NewItemButton','Создать*','new'),@('SortAndGroupButton','Сортировать*','sort'),@('ViewButton','Просмотреть*','view'),@('MoreButton','Подробнее*','more'))){Menu-Ui $menu[0] $menu[1] $menu[2]}
  Key-Ui 76 @(17);Pause-Ui 130;Save-Ui 'editing' 'address-selected' 'Ctrl+L'
  Key-Ui 39;Save-Ui 'editing' 'address-caret' 'Right arrow in address field'
  Key-Ui 27
  Key-Ui 69 @(17);Pause-Ui 130;Save-Ui 'editing' 'search-focus' 'Ctrl+E'
  Key-Ui 27
  # All file actions below apply only to the owned fixture. No files are opened or deleted.
  Point-Ui 290 292 'click';Pause-Ui 200;Save-Ui 'selection' 'single-file' 'Click a fixture file'
   foreach($b in $buttons | Where-Object {$_[2] -in 'cut-availability','copy-availability','rename-availability','share-availability','delete-availability'}){
    if(Hover-Ui (Button-Ui $b[0] $b[1])){Save-Ui 'hover-selected' ($b[2] -replace '-availability','') "Hover $($b[1]) with a selected file"}
  }
  Key-Ui 113;Pause-Ui 160;Save-Ui 'editing' 'rename-file' 'F2, cancel afterwards';Key-Ui 27
  Key-Ui 65 @(17);Save-Ui 'selection' 'all-files' 'Ctrl+A'
  Point-Ui 290 292 'right';Pause-Ui 280;Save-Ui 'context' 'file-context' 'Right click an owned fixture file';Key-Ui 27
  foreach($view in 1..8){
   Key-Ui (48+$view) @(17,16);Pause-Ui 200
   Point-Ui ($size.Width-90) ($size.Height-50)
   Save-Ui 'view' "mode-$view" "Ctrl+Shift+$view"
   Point-Ui 290 210;Pause-Ui 140
   Save-Ui 'view-hover' "mode-$view" "Hover first visible item in mode $view"
  }
  Key-Ui 54 @(17,16)
  Key-Ui 80 @(18,16);Pause-Ui 350;Save-Ui 'panel' 'details-open' 'Alt+Shift+P'
  Key-Ui 80 @(18,16);Pause-Ui 250
  Key-Ui 80 @(18);Pause-Ui 350;Save-Ui 'panel' 'preview-open' 'Alt+P'
  Key-Ui 80 @(18);Pause-Ui 250
   Key-Ui 84 @(17);Pause-Ui 400
   $tabCount=@(Elements-Ui | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::TabItem}).Count
   if($tabCount -gt 1){
    Save-Ui 'tabs' 'second-tab' 'Ctrl+T; multiple tabs confirmed through UI Automation'
    Key-Ui 9 @(17,16);Pause-Ui 200;Save-Ui 'tabs' 'first-tab-active' 'Ctrl+Shift+Tab'
   }
   # Restore the fixture explicitly; closing an unconfirmed tab could close the
   # entire Explorer window if a native popup consumed Ctrl+T.
   Key-Ui 27;Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($fixture);Key-Ui 13;Pause-Ui 400
  "Finished size $($size.Width)x$($size.Height), total $($script:rows.Count)"
 }
 if($script:rows.Count -lt $Limit){throw "Only $($script:rows.Count) unique frames; expected $Limit"}
} finally {
 if($h -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0)}
 $script:rows | Export-Csv "$out/index.csv" -NoTypeInformation -Encoding utf8
 $json=ConvertTo-Json -InputObject @($script:rows.ToArray()) -Depth 4 -Compress
 [IO.File]::WriteAllText("$out/frames.js", "const frames = $json;",[Text.UTF8Encoding]::new($false))
}
"PASS: $($script:rows.Count) unique Explorer frames; $script:skipped duplicates omitted; $script:attempt capture attempts"
