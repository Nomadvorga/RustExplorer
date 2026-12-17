$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Native-'+[guid]::NewGuid().ToString('N'))
$child=Join-Path $fixture 'Child'
[void][IO.Directory]::CreateDirectory($child)
foreach($i in 0..179){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:000}.txt' -f $i)),('Owned native file '+$i))}
[IO.File]::WriteAllText((Join-Path $child 'needle-β.txt'),'Owned nested Unicode search result')
$checks=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$run=$null
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
function Pause-Ui([int]$ms=200){Start-Sleep -Milliseconds $ms}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function Frame-Ui {[System.Windows.Automation.AutomationElement]::FromHandle($h)}
function Items-Ui {
 @((Frame-Ui).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})
}
function Item-Ui([string]$name){@(Items-Ui | Where-Object {$_.Current.Name -eq $name}) | Select-Object -First 1}
function Wait-Ui([scriptblock]$test,[int]$attempts=80){for($wait=0;$wait -lt $attempts;$wait++){if(& $test){return $true};Pause-Ui 100};return $false}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail});if(!$ok){throw "FAIL $name $detail"};"PASS $name $detail"}
function Select-Ui([string]$name){
 $item=Item-Ui $name;if(!$item){throw "Visible item missing: $name"}
 ([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Select()
 $item.SetFocus();[UiNative]::FocusControl($h);Pause-Ui
}
function Clipboard-Ui([int]$key,[string]$verb){
 $before=@(Get-Content -LiteralPath $env:RE_DIAGNOSTICS).Count
 Key-Ui $key @(17)
 # Installed Shell handlers can outlive Key-Ui's pause. Wait for this invocation
 # to return before changing keyboard focus; file contents are checked below.
 if(!(Wait-Ui {@(Get-Content -LiteralPath $env:RE_DIAGNOSTICS|Select-Object -Skip $before|Where-Object {$_.Contains("Files: invoked ${verb}: Ok(())")}).Count -gt 0})){
  throw "Shell clipboard command did not complete: $verb"
 }
}
function Navigate-Ui([string]$path){
 Key-Ui 76 @(17)
 if(!(Wait-Ui {[UiNative]::Class([UiNative]::Focus($h)) -eq 'Edit'})){throw 'Address editor did not receive focus'}
 Key-Ui 65 @(17);[UiNative]::Type($path)
 if(!(Wait-Ui {[UiNative]::EditValue([UiNative]::Focus($h)) -eq $path})){throw "Address editor did not receive the complete path: $path"}
 Key-Ui 13
 if(!(Wait-Ui { [UiNative]::Title($h) -like ((Split-Path $path -Leaf)+'*') })){throw "Navigation did not complete: $path"}
 Pause-Ui 300
}
function No-Shell-Ui { [UiNative]::List($h) -eq [intptr]::Zero }
function List-Ui {
 $condition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::List)
 $list=(Frame-Ui).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
 if(!$list){throw 'Native file list provider is missing'}
  $list
}
function Scroll-Ui {
  [System.Windows.Automation.ScrollPattern](List-Ui).GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 Assert-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-window'
 [void][UiNative]::MoveWindow($h,0,0,1200,800,$true);[UiNative]::Activate($h)
 Assert-Ui (Wait-Ui {Item-Ui 'Document000.txt'}) 'filesystem-first-visible-record'
 Assert-Ui (No-Shell-Ui) 'no-shell-file-list'
 $items=@(Items-Ui)
 Assert-Ui ($items.Count -gt 5 -and $items.Count -lt 60) 'viewport-is-virtualized' "visible=$($items.Count), total=181"
 [UiNative]::Capture($h,"$out/details.png",$false)
 $scroll=Scroll-Ui
 Assert-Ui $scroll.Current.VerticallyScrollable 'native-scroll-provider'
 for($i=0;$i -lt 18;$i++){[UiNative]::Wheel($h,700,400,-120);Pause-Ui 16}
 Pause-Ui 350
 Assert-Ui ($scroll.Current.VerticalScrollPercent -gt 0) 'wheel-changes-native-viewport' "$($scroll.Current.VerticalScrollPercent)"
 $scroll.SetScrollPercent(-1,0);Pause-Ui 300
  Assert-Ui ([bool](Item-Ui 'Document000.txt')) 'scroll-to-top-restores-first-row'
  Select-Ui 'Document001.txt'
  foreach($letter in 'Document050'.ToCharArray()){[void][UiNative]::PostMessage($h,258,[int]$letter,1)}
  Assert-Ui (Wait-Ui { $typed=Item-Ui 'Document050.txt';$typed -and ([System.Windows.Automation.SelectionItemPattern]$typed.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected }) 'typing-selects-and-reveals-offscreen-file'
  $scroll.SetScrollPercent(-1,0);Pause-Ui 300
 [IO.File]::WriteAllText((Join-Path $fixture '000-created.txt'),'Owned live update')
 Assert-Ui (Wait-Ui {Item-Ui '000-created.txt'}) 'watcher-observes-creation-without-refresh'
 Rename-Item -LiteralPath (Join-Path $fixture '000-created.txt') -NewName '000-renamed.txt'
 Assert-Ui (Wait-Ui {(Item-Ui '000-renamed.txt') -and !(Item-Ui '000-created.txt')}) 'watcher-observes-rename-without-refresh'
 Remove-Item -LiteralPath (Join-Path $fixture '000-renamed.txt')
 Assert-Ui (Wait-Ui {!(Item-Ui '000-renamed.txt')}) 'watcher-observes-deletion-without-refresh'
 Select-Ui 'Document000.txt'
 $first=Item-Ui 'Document000.txt'
 Assert-Ui ([System.Windows.Automation.SelectionItemPattern]$first.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected 'real-file-selection'
 Key-Ui 113
 Assert-Ui (Wait-Ui {[UiNative]::Class([UiNative]::Focus($h)) -eq 'Edit'}) 'native-view-rename-editor'
 $editor=[UiNative]::Focus($h)
 Assert-Ui ([UiNative]::EditValue($editor) -like 'Document000*') 'rename-target-is-selected-file'
 [UiNative]::EditText($editor,'000-Renamed.txt');Key-Ui 13
 Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $fixture '000-Renamed.txt') -PathType Leaf}) 'rename-changes-real-filesystem'
 Assert-Ui (!(Test-Path -LiteralPath (Join-Path $fixture 'Document000.txt'))) 'rename-removes-old-path'
 Assert-Ui (Wait-Ui {Item-Ui '000-Renamed.txt'}) 'renamed-row-updates'
 Key-Ui 78 @(17,16)
 Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $fixture 'Новая папка') -PathType Container}) 'new-folder-uses-real-operation'
 Key-Ui 27
 Assert-Ui (Wait-Ui {Item-Ui 'Новая папка'}) 'new-folder-visible'
 Key-Ui 90 @(17)
 Assert-Ui (Wait-Ui {!(Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'))}) 'undo-removes-owned-folder'
 Select-Ui '000-Renamed.txt';Key-Ui 93
 Assert-Ui (Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'}).Count -eq 1}) 'path-based-windows-context-menu'
 [UiNative]::Capture($h,"$out/context.png",$false);Key-Ui 27
  Assert-Ui (No-Shell-Ui) 'native-menu-does-not-create-shell-list'
   Select-Ui '000-Renamed.txt';Clipboard-Ui 67 'copy'
   Navigate-Ui $child;Clipboard-Ui 86 'paste'
  Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $child '000-Renamed.txt') -PathType Leaf}) 'clipboard-copy-paste-uses-real-paths'
  Assert-Ui ([IO.File]::ReadAllText((Join-Path $child '000-Renamed.txt')) -eq 'Owned native file 0') 'copied-file-content-is-real'
  Assert-Ui (Wait-Ui {Item-Ui 'needle-β.txt'}) 'child-folder-navigation-is-native'
   Select-Ui 'needle-β.txt';Clipboard-Ui 88 'cut';Navigate-Ui $fixture;Clipboard-Ui 86 'paste'
  Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $fixture 'needle-β.txt') -PathType Leaf) -and !(Test-Path -LiteralPath (Join-Path $child 'needle-β.txt'))}) 'clipboard-cut-paste-moves-real-file'
  # Restore the nested search fixture without using the application clipboard.
  Move-Item -LiteralPath (Join-Path $fixture 'needle-β.txt') -Destination (Join-Path $child 'needle-β.txt')
  Navigate-Ui $fixture
  Select-Ui 'Document001.txt'
  (Item-Ui 'Document002.txt').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection()
   Clipboard-Ui 67 'copy';Navigate-Ui $child;Clipboard-Ui 86 'paste'
  Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $child 'Document001.txt')) -and (Test-Path -LiteralPath (Join-Path $child 'Document002.txt'))}) 'multiple-selection-copies-all-real-files'
  Assert-Ui ([IO.File]::ReadAllText((Join-Path $child 'Document001.txt')) -eq 'Owned native file 1' -and [IO.File]::ReadAllText((Join-Path $child 'Document002.txt')) -eq 'Owned native file 2') 'multiple-selection-keeps-both-file-contents'
  Navigate-Ui $fixture
  Select-Ui '000-Renamed.txt';$wide=(List-Ui).Current.BoundingRectangle.Width;Key-Ui 80 @(18)
  Assert-Ui (Wait-Ui {(List-Ui).Current.BoundingRectangle.Width -le $wide-280}) 'preview-panel-open'
  Pause-Ui 800;[UiNative]::Capture($h,"$out/preview.png",$false);Key-Ui 80 @(18)
  Assert-Ui (Wait-Ui {(List-Ui).Current.BoundingRectangle.Width -eq $wide}) 'preview-close-restores-viewport'
 $layouts=[Collections.Generic.HashSet[string]]::new()
 foreach($mode in 1..8){
  Key-Ui (48+$mode) @(17,16);Pause-Ui 250
  $visible=@(Items-Ui);Assert-Ui ($visible.Count -gt 0) "native-view-mode-$mode" "visible=$($visible.Count)"
  [void]$layouts.Add($visible[0].Current.BoundingRectangle.ToString())
  Assert-Ui (No-Shell-Ui) "mode-$mode-has-no-shell-list"
  [UiNative]::Capture($h,"$out/view-$mode.png",$false)
 }
 Assert-Ui ($layouts.Count -ge 6) 'view-modes-have-distinct-geometries' "$($layouts.Count)"
 Key-Ui 54 @(17,16)
 $uri='search-ms:query=needle&crumb=location:'+ [uri]::EscapeDataString($fixture)
 Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($uri);Key-Ui 13
 Assert-Ui (Wait-Ui {Item-Ui 'needle-β.txt'}) 'native-search-finds-nested-unicode-file'
 Assert-Ui (No-Shell-Ui) 'search-does-not-create-shell-results-folder'
 [UiNative]::Capture($h,"$out/search.png",$false)
 Key-Ui 116
 Assert-Ui (Wait-Ui {Item-Ui 'needle-β.txt'}) 'search-refresh-retains-real-result'
 Key-Ui 37 @(18)
  Assert-Ui (Wait-Ui {Item-Ui '000-Renamed.txt'}) 'history-restores-filesystem-view'
  [IO.File]::WriteAllText((Join-Path $fixture 'cross-parent-alpha.txt'),'Owned first search result')
  [IO.File]::WriteAllText((Join-Path $child 'cross-parent-beta.txt'),'Owned second search result')
  $uri='search-ms:query=cross-parent-&crumb=location:'+ [uri]::EscapeDataString($fixture)
  Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($uri);Key-Ui 13
  Assert-Ui (Wait-Ui {(Item-Ui 'cross-parent-alpha.txt') -and (Item-Ui 'cross-parent-beta.txt')}) 'search-exposes-results-from-different-parent-folders'
  Select-Ui 'cross-parent-alpha.txt'
  (Item-Ui 'cross-parent-beta.txt').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection()
  Key-Ui 93
  Assert-Ui (Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'}).Count -eq 1}) 'cross-folder-selection-opens-real-context-menu'
   Key-Ui 27;Clipboard-Ui 67 'copy'
  $target=Join-Path $child 'Copies';[void][IO.Directory]::CreateDirectory($target)
   Navigate-Ui $target;Clipboard-Ui 86 'paste'
  Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $target 'cross-parent-alpha.txt')) -and (Test-Path -LiteralPath (Join-Path $target 'cross-parent-beta.txt'))}) 'cross-folder-selection-copies-all-results'
  Assert-Ui ([IO.File]::ReadAllText((Join-Path $target 'cross-parent-alpha.txt')) -eq 'Owned first search result' -and [IO.File]::ReadAllText((Join-Path $target 'cross-parent-beta.txt')) -eq 'Owned second search result') 'cross-folder-copy-preserves-result-contents'
  Navigate-Ui $fixture
  foreach($width in 800,920,1320){[void][UiNative]::MoveWindow($h,0,0,$width,760,$true);Pause-Ui 250;Assert-Ui (No-Shell-Ui) "resize-$width-stays-native";[UiNative]::Capture($h,"$out/width-$width.png",$false)}
  Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type('::{20D04FE0-3AEA-1069-A2D8-08002B30309D}');Key-Ui 13
  Assert-Ui (Wait-Ui {!(No-Shell-Ui)}) 'virtual-computer-retains-windows-view'
  Navigate-Ui $fixture
  Assert-Ui (Wait-Ui {(No-Shell-Ui) -and (Item-Ui '000-Renamed.txt')}) 'return-from-virtual-folder-unloads-shell-view'
  Key-Ui 84 @(17)
  Assert-Ui (Wait-Ui {[UiNative]::Title($h) -like 'Главная*'}) 'new-tab-keeps-home-working'
  Navigate-Ui $child
  Assert-Ui (Wait-Ui {(No-Shell-Ui) -and (Item-Ui 'needle-β.txt')}) 'home-to-filesystem-transition-is-native'
  Key-Ui 9 @(17)
  Assert-Ui (Wait-Ui {[UiNative]::Title($h) -like ((Split-Path $fixture -Leaf)+'*')}) 'tab-switch-restores-own-filesystem-model'
  [UiNative]::Wheel($h,700,400,-120);Key-Ui 9 @(17);Key-Ui 9 @(17)
  for($i=0;$i -lt 10;$i++){[UiNative]::Wheel($h,700,400,-120);Pause-Ui 16};Pause-Ui 350
  Assert-Ui ((Scroll-Ui).Current.VerticalScrollPercent -gt 0) 'wheel-scroll-survives-tab-switch'
  Key-Ui 87 @(17)
  Assert-Ui (Wait-Ui {(No-Shell-Ui) -and (Item-Ui 'needle-β.txt')}) 'closing-native-tab-restores-another-native-tab'
}finally{
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){try{[UiNative]::Capture($h,"$out/final.png",$false)}catch{};[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()}
 $checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 # All files in this unique directory were created by this script or its tested operations.
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
 if($key){foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24){$path=[Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24);if($path.StartsWith($fixture.ToLowerInvariant())){Remove-ItemProperty $key.PSPath -Name $name}}}}
}
