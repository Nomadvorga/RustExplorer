$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
Add-Type @'
using System;using System.Runtime.InteropServices;
public static class OptionsNative {
 [DllImport("user32")] public static extern IntPtr SendMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
 [DllImport("user32")] public static extern IntPtr GetDlgItem(IntPtr h,int id);
  [DllImport("user32")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32")] public static extern int GetDlgCtrlID(IntPtr h);
  [DllImport("user32",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessageW(string name);
}
'@
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$id='integration-'+[guid]::NewGuid().ToString('N')
$env:RE_OPTIONS_TEST_ID=$id
$settingsPath='Software\RustExplorer\OptionsTests\'+$id
$fixture=Join-Path $out $id
[void][IO.Directory]::CreateDirectory($fixture)
$checks=[Collections.Generic.List[object]]::new()
$runs=[Collections.Generic.List[System.Diagnostics.Process]]::new()
$windows=[Collections.Generic.List[intptr]]::new()
$h=[intptr]::Zero
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
function Pause-Ui([int]$ms=150){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$test,[int]$attempts=100){for($wait=0;$wait -lt $attempts;$wait++){if(& $test){return $true};Pause-Ui 80};return $false}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){
 $checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail})
 if(!$ok){throw "FAIL $name $detail"};"PASS $name $detail"
}
function Key-Ui([int]$key,[int[]]$mods=@(),[intptr]$window=$h){[UiNative]::Key($window,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($window)}
function Elements-Ui([intptr]$window=$h){
 @([System.Windows.Automation.AutomationElement]::FromHandle($window).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition))
}
function Items-Ui([intptr]$window=$h){@(Elements-Ui $window | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})}
function Item-Ui([string]$name,[intptr]$window=$h){Items-Ui $window | Where-Object {$_.Current.Name -eq $name} | Select-Object -First 1}
function Select-Ui([string]$name){
 $item=Item-Ui $name;if(!$item){throw "Visible item missing: $name"}
 ([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Select()
 $item.SetFocus();[UiNative]::FocusControl($h);Pause-Ui
}
function Selected-Ui([string]$name){$item=Item-Ui $name;$item -and ([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}
function Navigate-Ui([string]$path){
 Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($path);Key-Ui 13;Pause-Ui 350
}
function Start-Ui {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 $runs.Add($run)
 $script:newWindow=[intptr]::Zero
 Assert-Ui (Wait-Ui {$script:newWindow=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$newWindow -ne [intptr]::Zero}) 'owned-window' "pid=$($run.Id)"
 $windows.Add($newWindow)
 [void][UiNative]::MoveWindow($newWindow,0,0,1200,800,$true)
 [UiNative]::Activate($newWindow)
 $newWindow
}
function Open-Options {
 [UiNative]::Activate($h)
 $bounds=[UiNative]::ClientBounds($h)
 [UiNative]::Point($h,$bounds.Left+712,$bounds.Top+112,'click')
 Assert-Ui (Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}).Count -eq 1}) 'more-menu-opens'
 Key-Ui 35;Key-Ui 13
 $script:sheet=[intptr]::Zero
 Assert-Ui (Wait-Ui {$script:sheet=[UiNative]::Frame('#32770','Параметры папок — RustExplorer',[UiNative]::Owner($h));$sheet -ne [intptr]::Zero}) 'app-owned-folder-options'
 $sheet
}
function Page-Ui([int]$index){
 [void][OptionsNative]::SendMessageW($sheet,1125,$index,0)
 Pause-Ui
 [OptionsNative]::SendMessageW($sheet,1154,$index,0)
}
function Toggle-Row([string]$title){
 $page=Page-Ui 1
 $tree=@([UiNative]::Children($page)|Where-Object {[UiNative]::Class($_) -eq 'SysTreeView32'})[0]
 if(!$tree){throw 'Native options tree missing'}
  $index=switch($title){
  'Показывать скрытые файлы, папки и диски' {31}
  'Не показывать скрытые файлы, папки и диски' {30}
   'Скрывать расширения для зарегистрированных типов файлов' {28}
   'Выводить полный путь в заголовке окна' {10}
  'Скрывать защищенные системные файлы (рекомендуется)' {25}
  default {throw "Unknown test row: $title"}
 }
 function Walk-Tree([intptr]$item){
  while($item -ne [intptr]::Zero){
   $item
   Walk-Tree ([OptionsNative]::SendMessageW($tree,4362,4,$item))
   $item=[OptionsNative]::SendMessageW($tree,4362,1,$item)
  }
 }
 $rows=@(Walk-Tree ([OptionsNative]::SendMessageW($tree,4362,0,0)))
 if($rows.Count -ne 33){throw "Unexpected native options tree: $($rows.Count) rows"}
 [void][OptionsNative]::SendMessageW($tree,4363,9,$rows[$index])
 [void][OptionsNative]::SendMessageW($tree,4372,0,$rows[$index])
 [UiNative]::FocusControl($tree);Key-Ui 32 @() $sheet
}
function Start-Default-Ui {
 $run=Start-Process $env:RE_EXE -PassThru
 $runs.Add($run)
 $script:newWindow=[intptr]::Zero
 [void](Assert-Ui (Wait-Ui {$script:newWindow=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$newWindow -ne [intptr]::Zero}) 'owned-default-window' "pid=$($run.Id)")
 $windows.Add($newWindow)
 [void][UiNative]::MoveWindow($newWindow,0,0,1200,800,$true)
 [UiNative]::Activate($newWindow)
 $newWindow
}
function Set-Startup([int]$value) {
 $page=Page-Ui 0
 $combo=[OptionsNative]::GetDlgItem($page,30108)
 if($combo -eq [intptr]::Zero){throw 'Startup selector missing'}
 [void][OptionsNative]::SendMessageW($combo,334,$value,0) # CB_SETCURSEL
 [void][UiNative]::PostMessage($page,273,[intptr]((1 -shl 16) -bor 30108),$combo) # CBN_SELCHANGE
 Pause-Ui
}
function Apply-Ui {
 [void][UiNative]::PostMessage($sheet,273,12321,0)
 Assert-Ui (Wait-Ui {![OptionsNative]::IsWindowEnabled([OptionsNative]::GetDlgItem($sheet,12321))}) 'apply-finishes-and-clears-dirty'
 Pause-Ui 250
}
function Close-Options([bool]$ok=$false){
 [void][UiNative]::PostMessage($sheet,273,$(if($ok){1}else{2}),0)
 Assert-Ui (Wait-Ui {![UiNative]::IsWindow($sheet)}) 'options-close'
 [UiNative]::Activate($h);Pause-Ui 250
}
function Saved-Value([int]$index){
 $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath)
 try{$bytes=[byte[]]$key.GetValue('State');[int]$bytes[16+$index]}finally{$key.Dispose()}
}
function Reload-ExtensionPolicy([byte]$value){
 $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath,$true)
 try{$record=[byte[]]$key.GetValue('State');$record[22]=$value;$key.SetValue('State',$record,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
 $message=[OptionsNative]::RegisterWindowMessageW('RustExplorer.Options.Changed.1')
 if(!$message){throw 'Options change message registration failed'}
 foreach($window in $windows){[void][UiNative]::PostMessage($window,$message,0,0)}
}
function Hold-Rectangle {
 $last=(Item-Ui 'unknown-match.reopts_unknown_9c2').Current.BoundingRectangle
 $target=@(Items-Ui|Where-Object {$_.Current.Name -like 'renamed-match*'})[0].Current.BoundingRectangle
 [UiNative]::Point($h,[int]$last.Left+70,[int]$last.Bottom+20,'press');Pause-Ui 50
 [UiNative]::Point($h,[int]$target.Left+180,[int]$target.Top+2);Pause-Ui 120
 [pscustomobject]@{X=[int]$target.Left+180;Y=[int]$target.Top+2}
}
try {
 # Seed all fields in an isolated application namespace. Never write Explorer
 # values or the production RustExplorer Options key.
 [byte[]]$bytes=[Text.Encoding]::ASCII.GetBytes('REOPT001')+[BitConverter]::GetBytes([uint64]65535)+[byte[]]@(0,0,0,1,0,0,0,0,0,0,0,1,0,1,0,1)
 $key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($settingsPath)
 try{$key.SetValue('State',$bytes,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
 foreach($name in 'plain-match.txt','hidden-match.txt','system-match.txt','protected-match.txt','unknown-match.reopts_unknown_9c2','.dot-match'){
  [IO.File]::WriteAllText((Join-Path $fixture $name),'Owned settings fixture')
 }
 foreach($pair in @(@('hidden-match.txt',2),@('system-match.txt',4),@('protected-match.txt',6))){[IO.File]::SetAttributes((Join-Path $fixture $pair[0]),[IO.FileAttributes]$pair[1])}
 foreach($pair in @(@('visible-dir',0),@('hidden-dir',2),@('system-dir',4),@('protected-dir',6))){
  $dir=Join-Path $fixture $pair[0];[void][IO.Directory]::CreateDirectory($dir)
  [IO.File]::WriteAllText((Join-Path $dir ($pair[0]+'-nested-match.txt')),'Owned nested settings fixture')
  if($pair[1]){[IO.File]::SetAttributes($dir,[IO.FileAttributes]$pair[1])}
 }
 $started=@(Start-Ui);$h=[intptr]$started[-1]
 Assert-Ui (Wait-Ui {Item-Ui 'plain-match.txt'}) 'initial-visible-real-name'
 Assert-Ui (!(Item-Ui 'hidden-match.txt') -and !(Item-Ui 'protected-match.txt') -and (Item-Ui 'system-match.txt')) 'initial-hidden-protected-and-system-only-policy'
 Assert-Ui ([bool](Item-Ui '.dot-match')) 'ordinary-dot-name-remains-visible'
 $first=$h
 $started=@(Start-Ui);$second=[intptr]$started[-1]
 $h=$first;[UiNative]::Activate($h)
 Select-Ui 'plain-match.txt'
 Key-Ui 84 @(17);Navigate-Ui $fixture
 Assert-Ui (Wait-Ui {Item-Ui 'plain-match.txt'}) 'second-tab-listing'
 $search='search-ms:query=match&crumb=location:'+ [uri]::EscapeDataString($fixture)
 Navigate-Ui $search
 Assert-Ui (Wait-Ui {Item-Ui 'visible-dir-nested-match.txt'}) 'initial-search-recurses-visible-subtree'
 Assert-Ui (!(Item-Ui 'hidden-dir-nested-match.txt') -and !(Item-Ui 'protected-dir-nested-match.txt') -and (Item-Ui 'system-dir-nested-match.txt')) 'initial-search-descent-policy'
 Select-Ui 'plain-match.txt'
 $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
 $general=Page-Ui 0
 Assert-Ui (![OptionsNative]::IsWindowEnabled([OptionsNative]::GetDlgItem($general,30102))) 'unsupported-single-click-disabled'
 Toggle-Row 'Показывать скрытые файлы, папки и диски'
 Toggle-Row 'Скрывать расширения для зарегистрированных типов файлов'
 Apply-Ui
 Assert-Ui ((Saved-Value 4) -eq 1 -and (Saved-Value 6) -eq 1 -and (Saved-Value 5) -eq 0) 'apply-persists-only-supported-draft'
 Toggle-Row 'Не показывать скрытые файлы, папки и диски'
 Close-Options
 Assert-Ui ((Saved-Value 4) -eq 1) 'cancel-retains-earlier-apply'
 Assert-Ui (Wait-Ui {(Item-Ui 'hidden-dir-nested-match') -and (Item-Ui 'hidden-match') -and (Item-Ui 'plain-match')}) 'apply-restarts-active-search-and-updates-uia-labels'
 Assert-Ui (!(Item-Ui 'protected-match') -and !(Item-Ui 'protected-dir-nested-match')) 'protected-remains-hidden-after-show-hidden'
 Assert-Ui ([bool](Item-Ui 'unknown-match.reopts_unknown_9c2')) 'unknown-extension-keeps-suffix'
 Assert-Ui (Selected-Ui 'plain-match') 'active-search-selection-restored-by-path'
 [UiNative]::Capture($h,"$out/search-applied.png",$false)
 Assert-Ui (Wait-Ui {(Item-Ui 'hidden-match' $second) -and (Item-Ui 'plain-match' $second)}) 'apply-refreshes-second-process'
 Key-Ui 9 @(17)
 Assert-Ui (Wait-Ui {(Item-Ui 'plain-match') -and (Item-Ui 'hidden-match')}) 'inactive-folder-tab-refreshed'
 Assert-Ui (Selected-Ui 'plain-match') 'inactive-folder-selection-restored-by-path'
 Select-Ui 'plain-match';Key-Ui 113
 Assert-Ui (Wait-Ui {[UiNative]::Class([UiNative]::Focus($h)) -eq 'Edit'}) 'rename-editor-opens'
 $editor=[UiNative]::Focus($h)
 Assert-Ui ([UiNative]::EditValue($editor) -eq 'plain-match') 'rename-editor-uses-app-label'
 [UiNative]::EditText($editor,'renamed-match');Key-Ui 13
 Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $fixture 'renamed-match.txt')}) 'rename-preserves-hidden-real-extension'
 Assert-Ui (!(Test-Path -LiteralPath (Join-Path $fixture 'renamed-match'))) 'rename-does-not-drop-extension'
 Assert-Ui (Wait-Ui {Item-Ui 'renamed-match'}) 'rename-refreshes-display-label'
 $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
 Toggle-Row 'Скрывать защищенные системные файлы (рекомендуется)'
 $script:warning=[intptr]::Zero
 Assert-Ui (Wait-Ui {$script:warning=[UiNative]::Frame('#32770','Параметры папок',[UiNative]::Owner($h));$warning -ne [intptr]::Zero -and $warning -ne $sheet}) 'protected-files-confirmation'
 [void][UiNative]::PostMessage($warning,273,6,0);Pause-Ui
 Apply-Ui;Close-Options
 Assert-Ui (Wait-Ui {Item-Ui 'protected-match'}) 'protected-files-shown-after-both-gates'
 $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
 $page=Page-Ui 2
 [void][UiNative]::PostMessage($page,273,30984,0);Pause-Ui
 Apply-Ui;Close-Options
 Key-Ui 9 @(17)
 Assert-Ui (Wait-Ui {(Item-Ui 'protected-match') -and (Item-Ui 'hidden-dir-nested-match') -and !(Item-Ui 'system-dir-nested-match') -and !(Item-Ui 'protected-dir-nested-match')}) 'search-system-folders-off-prunes-ancestors-and-restarts-inactive-search'
 Assert-Ui ([bool](Item-Ui 'system-match')) 'search-system-folder-setting-keeps-system-only-file'
 # The same Options route must work when the active tab is a Shell namespace.
 Navigate-Ui '::{20D04FE0-3AEA-1069-A2D8-08002B30309D}'
 Assert-Ui (Wait-Ui {[UiNative]::List($h) -ne [intptr]::Zero}) 'virtual-computer-uses-shell-host'
 $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
 [UiNative]::Capture($sheet,"$out/options-from-shell.png",$false)
 Close-Options
 Navigate-Ui $fixture
  Assert-Ui (Wait-Ui {Item-Ui 'renamed-match'}) 'return-from-shell-keeps-app-settings'
  [UiNative]::Capture($h,"$out/listing-applied.png",$false)
  Select-Ui 'renamed-match';Key-Ui 80 @(18);Pause-Ui 600
  [UiNative]::Capture($h,"$out/preview-hidden-extension.png",$false)
  Key-Ui 80 @(18)
  $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
  Toggle-Row 'Скрывать расширения для зарегистрированных типов файлов'
  $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath,$true)
  try{$saved=[byte[]]$key.GetValue('State');$key.SetValue('State',[byte[]]@(1,2,3),[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
  [void][UiNative]::PostMessage($sheet,273,12321,0)
  $script:saveError=[intptr]::Zero
  Assert-Ui (Wait-Ui {$script:saveError=[UiNative]::Frame('#32770','RustExplorer',[UiNative]::Owner($h));$saveError -ne [intptr]::Zero -and $saveError -ne $sheet}) 'failed-apply-shows-owned-error-popup'
  [UiNative]::Capture($saveError,"$out/save-error.png",$false)
   $errorChildren=@([UiNative]::Children($saveError)|ForEach-Object{[pscustomobject]@{Handle=$_;Class=[UiNative]::Class($_);Title=[UiNative]::Title($_);Id=[OptionsNative]::GetDlgCtrlID($_)}})
   $errorChildren|Export-Csv "$out/save-error-controls.csv" -NoTypeInformation -Encoding utf8
   $errorOk=@($errorChildren|Where-Object {$_.Class -eq 'Button' -and [UiNative]::IsWindowVisible([intptr]$_.Handle) -and [OptionsNative]::IsWindowEnabled([intptr]$_.Handle)})
   # The localized message box uses Cyrillic "ОК" and IDCANCEL on this build.
   # Resolve its single enabled button from the live controls.
   if($errorOk.Count -ne 1){throw "Unexpected save-error buttons: $($errorOk.Count)"}
   [void][UiNative]::PostMessage([intptr]$errorOk[0].Handle,245,0,0)
   Assert-Ui (Wait-Ui {![UiNative]::IsWindowVisible($saveError)}) 'save-error-dismissed'
  Assert-Ui ([UiNative]::IsWindow($sheet) -and [OptionsNative]::IsWindowEnabled([OptionsNative]::GetDlgItem($sheet,12321))) 'failed-apply-keeps-dialog-and-draft'
  $key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($settingsPath,$true)
  try{Assert-Ui (([byte[]]$key.GetValue('State')).Length -eq 3) 'failed-apply-preserves-invalid-stored-record';$key.SetValue('State',$saved,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
  Apply-Ui;Close-Options $true
   Assert-Ui (Wait-Ui {Item-Ui 'renamed-match.txt'}) 'retry-applies-retained-extension-draft'
   Assert-Ui (Wait-Ui {Item-Ui 'renamed-match.txt' $second}) 'retry-refreshes-other-process'
   $end=Hold-Rectangle
   $selectedBefore=@(Items-Ui|Where-Object {([System.Windows.Automation.SelectionItemPattern]$_.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}).Count
   Assert-Ui ($selectedBefore -gt 0) 'captured-options-fixture-has-rectangle-selection'
   Reload-ExtensionPolicy 1;Pause-Ui 350
   Assert-Ui ((Item-Ui 'renamed-match.txt') -and !(Item-Ui 'renamed-match')) 'external-options-wait-for-captured-pointer-release'
   [UiNative]::Point($h,$end.X,$end.Y,'release')
   Assert-Ui (Wait-Ui {Item-Ui 'renamed-match'}) 'pointer-release-applies-deferred-options'
   $selectedAfter=@(Items-Ui|Where-Object {([System.Windows.Automation.SelectionItemPattern]$_.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}).Count
   Assert-Ui ($selectedAfter -eq $selectedBefore) 'deferred-options-preserve-rectangle-selected-paths'
   $end=Hold-Rectangle
   Reload-ExtensionPolicy 0;Pause-Ui 350
   Assert-Ui ((Item-Ui 'renamed-match') -and !(Item-Ui 'renamed-match.txt')) 'external-options-wait-for-captured-pointer-cancel'
   Key-Ui 27
    Assert-Ui (Wait-Ui {Item-Ui 'renamed-match.txt'}) 'escape-cancel-applies-deferred-options'
    foreach($number in 0..119){[IO.File]::WriteAllText((Join-Path $fixture ('ZZ-Scroll-{0:D3}.txt' -f $number)),'Owned scrollbar settings fixture')}
    Key-Ui 54 @(17,16)
    $script:filesList=$null;$script:scrollPattern=$null
    Assert-Ui (Wait-Ui {
      $script:filesList=Elements-Ui $h|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1
      if(!$filesList){return $false}
      $script:scrollPattern=[System.Windows.Automation.ScrollPattern]$filesList.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
      $scrollPattern.Current.VerticallyScrollable
    }) 'settings-fixture-has-real-vertical-scrollbar'
    $scrollPattern.SetScrollPercent(-1,0);Pause-Ui 300
    Select-Ui 'renamed-match.txt'
    $body=$filesList.Current.BoundingRectangle
    $firstRow=@(Items-Ui|Sort-Object {$_.Current.BoundingRectangle.Top})[0].Current.BoundingRectangle
    $scrollX=[int]$body.Right-6;$scrollY=[int]$firstRow.Top+8
    [UiNative]::Point($h,$scrollX,$scrollY,'press');Pause-Ui 100
    Reload-ExtensionPolicy 1
    [void][UiNative]::PostMessage($h,32838,0,0) # WM_APP + 70: association observer message.
    Pause-Ui 350
    Assert-Ui ((Item-Ui 'renamed-match.txt') -and !(Item-Ui 'renamed-match')) 'options-and-associations-wait-during-scrollbar-capture'
    Assert-Ui (Selected-Ui 'renamed-match.txt') 'scrollbar-capture-keeps-selected-real-path'
    [UiNative]::Point($h,$scrollX,$scrollY,'release')
    Assert-Ui (Wait-Ui {Item-Ui 'renamed-match'}) 'scrollbar-release-applies-pending-label-policy'
    Assert-Ui (Selected-Ui 'renamed-match') 'scrollbar-release-restores-selection-by-path'
    [UiNative]::Capture($h,"$out/scrollbar-options-released.png",$false)
    $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
    Toggle-Row 'Выводить полный путь в заголовке окна'
    Apply-Ui;Close-Options
    Assert-Ui ([UiNative]::Title($h).StartsWith($fixture,[StringComparison]::OrdinalIgnoreCase)) 'full-path-caption-after-apply' ([UiNative]::Title($h))
    Navigate-Ui (Join-Path $fixture 'visible-dir')
    Assert-Ui (Wait-Ui {[UiNative]::Title($h).StartsWith((Join-Path $fixture 'visible-dir'),[StringComparison]::OrdinalIgnoreCase)}) 'full-path-caption-after-navigation' ([UiNative]::Title($h))
    $opened=@(Open-Options);$sheet=[intptr]$opened[-1]
    Set-Startup 2
    Apply-Ui;Close-Options
    $downloads=[IO.Path]::GetFullPath((Join-Path $env:USERPROFILE 'Downloads'))
    $shellApp=New-Object -ComObject Shell.Application
    $downloadsName=$shellApp.NameSpace($downloads).Self.Name
    if(!$downloadsName){throw 'Shell did not provide the localized Downloads name'}
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($shellApp)
    Key-Ui 84 @(17)
    $downloadsCaption="$downloadsName — RustExplorer"
    Assert-Ui (Wait-Ui {[UiNative]::Title($h) -eq $downloadsCaption}) 'new-tab-uses-startup-downloads' ([UiNative]::Title($h))
    $defaultWindow=Start-Default-Ui
    $previous=$h;$h=$defaultWindow
    Assert-Ui (Wait-Ui {[UiNative]::Title($h) -eq $downloadsCaption}) 'no-argument-launch-uses-startup-downloads' ([UiNative]::Title($h))
    $h=$previous
    $explicitWindow=@(Start-Ui);$explicit=[intptr]$explicitWindow[-1]
    Assert-Ui (Wait-Ui {[UiNative]::Title($explicit).StartsWith($fixture,[StringComparison]::OrdinalIgnoreCase)}) 'explicit-launch-target-overrides-startup' ([UiNative]::Title($explicit))
}finally{
 foreach($window in $windows){if([UiNative]::IsWindow($window)){try{[UiNative]::ResetKeys($window)}catch{};foreach($popup in [UiNative]::Popups($window)){[void][UiNative]::PostMessage($popup,16,0,0)};[void][UiNative]::PostMessage($window,16,0,0)}}
 foreach($run in $runs){if(!$run.WaitForExit(3000)){$run.Kill()}}
 $checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($settingsPath,$false)
 if(Test-Path -LiteralPath $fixture){foreach($entry in Get-ChildItem -LiteralPath $fixture -Recurse -Force){[IO.File]::SetAttributes($entry.FullName,[IO.FileAttributes]::Normal)};Remove-Item -LiteralPath $fixture -Recurse -Force}
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
 if($key){foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24){$path=[Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24);if($path.StartsWith($fixture.ToLowerInvariant())){Remove-ItemProperty $key.PSPath -Name $name}}}}
 Remove-Item Env:\RE_OPTIONS_TEST_ID -ErrorAction SilentlyContinue
}
