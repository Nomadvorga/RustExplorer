$ErrorActionPreference='Stop'
if($env:RE_UI_INPUT -ne '1'){throw 'RE_UI_INPUT=1 explicitly enables this authorized visible-desktop test'}
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ole-input.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Threading,System.Threading.Thread,System.ComponentModel.Primitives
if([OleInput]::Desktop() -ne 'Default'){throw 'The pointer test requires the visible Default desktop'}
[OleInput]::RequireIdle()
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('RightDrag-'+[guid]::NewGuid().ToString('N'))
$source=Join-Path $fixture 'Source';$target=Join-Path $fixture 'Target'
foreach($folder in $source,$target){[void][IO.Directory]::CreateDirectory($folder)}
$payloads=[ordered]@{'Copy α.txt'='First right drag';'Копия β.txt'='Second right drag';'Move δ.txt'='Move only this file';'Link λ.txt'='Resolve the actual shortcut';'Cancel μ.txt'='Keep this source unchanged';'Escape ν.txt'='Cancel before dropping'}
foreach($name in $payloads.Keys){[IO.File]::WriteAllText((Join-Path $source $name),$payloads[$name])}
$checks=[Collections.Generic.List[object]]::new();$runs=[Collections.Generic.List[Diagnostics.Process]]::new()
$a=[intptr]::Zero;$b=[intptr]::Zero;$popup=[intptr]::Zero
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
$previousForeground=[OleInput]::GetForegroundWindow();$previousPoint=[Drawing.Point]::Empty;[void][OleInput]::GetCursorPos([ref]$previousPoint)
function Pause-Ui([int]$ms=120){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$value,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$value;Detail=$detail});if(!$value){throw "$name $detail"};Write-Host "PASS $name $detail"}
function Wait-Ui([scriptblock]$condition){for($attempt=0;$attempt -lt 100;$attempt++){if(&$condition){return $true};Pause-Ui 100};$false}
function Elements-Ui($owner){@([System.Windows.Automation.AutomationElement]::FromHandle($owner).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition))}
function Item-Ui($owner,[string]$name){Elements-Ui $owner|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq $name}|Select-Object -First 1}
function Select-Ui([string[]]$names){
 [OleInput]::Activate($a)
 foreach($index in 0..($names.Count-1)){$item=Item-Ui $a $names[$index];if(!$item){throw "Missing owned source: $($names[$index])"};$pattern=[System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern);if($index -eq 0){$pattern.Select()}else{$pattern.AddToSelection()}}
 Pause-Ui
}
function SourcePoint-Ui([string]$name){$r=(Item-Ui $a $name).Current.BoundingRectangle;[Drawing.Point]::new([int]$r.Left+90,[int]($r.Top+$r.Height/2))}
function TargetPoint-Ui {$list=Elements-Ui $b|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1;$r=$list.Current.BoundingRectangle;[Drawing.Point]::new([int]$r.Left+140,[int]$r.Bottom-80)}
function RightDrag-Ui([string]$name,[string]$case){
 $start=SourcePoint-Ui $name;$end=TargetPoint-Ui
 [OleInput]::Drag($a,$b,$start.X,$start.Y,$end.X,$end.Y,0,$false,$true)
 Assert-Ui (Wait-Ui {$script:popup=[OleInput]::NativePopup($runs[0].Id,$runs[1].Id);$popup -ne [intptr]::Zero}) "$case-opens-native-drop-menu"
 $entries=@([OleInput]::MenuEntries($popup));$entries|ConvertTo-Json|Set-Content -LiteralPath "$out/$case-menu.json" -Encoding utf8
 [OleInput]::Capture($popup,"$out/$case-menu.png")
 return $entries
}
function Choose-Ui($entries,[string]$expression,[string]$case){
 $choices=@($entries|Where-Object {$_.Enabled -and !$_.Separator -and ($_.Text.Replace('&','') -match $expression)})
 Assert-Ui ($choices.Count -eq 1) "$case-observed-choice-is-unambiguous" (($entries|ForEach-Object {$_.Text})-join ' | ')
 [OleInput]::ChooseMenu($popup,$runs[0].Id,$runs[1].Id,$choices[0].Position)
 Assert-Ui (Wait-Ui {[OleInput]::NativePopup($runs[0].Id,$runs[1].Id) -eq [intptr]::Zero}) "$case-closes-drop-menu"
}
try {
 $width=[OleInput]::GetSystemMetrics(0);$height=[OleInput]::GetSystemMetrics(1)
 if($width -lt 1420 -or $height -lt 600){throw 'The owned-window pointer test needs at least 1420x600'}
 foreach($folder in $source,$target){$runs.Add((Start-Process $env:RE_EXE -ArgumentList ('"'+$folder+'"') -PassThru))}
 Assert-Ui (Wait-Ui {$script:a=[OleInput]::Frame($runs[0].Id);$script:b=[OleInput]::Frame($runs[1].Id);$a -ne [intptr]::Zero -and $b -ne [intptr]::Zero}) 'two-owned-right-drag-windows'
 [OleInput]::Place($a,0,0,700,[Math]::Min(800,$height-50));[OleInput]::Place($b,$width-710,0,700,[Math]::Min(800,$height-50))
 Assert-Ui (Wait-Ui {(Item-Ui $a 'Copy α.txt') -and (Item-Ui $a 'Копия β.txt') -and (Elements-Ui $b|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List})}) 'all-owned-source-files-ready'
 Select-Ui @('Copy α.txt','Копия β.txt');$entries=RightDrag-Ui 'Copy α.txt' 'copy'
 Assert-Ui (!(Test-Path -LiteralPath (Join-Path $target 'Copy α.txt')) -and !(Test-Path -LiteralPath (Join-Path $target 'Копия β.txt'))) 'right-drag-waits-for-menu-choice'
 Choose-Ui $entries '(?i)копир|copy' 'copy'
 Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $target 'Copy α.txt')) -and (Test-Path -LiteralPath (Join-Path $target 'Копия β.txt'))}) 'right-drag-copy-transfers-complete-selection'
 foreach($name in @('Copy α.txt','Копия β.txt')){Assert-Ui ([IO.File]::ReadAllText((Join-Path $target $name)) -eq $payloads[$name] -and [IO.File]::ReadAllText((Join-Path $source $name)) -eq $payloads[$name]) "copy-preserves-both-contents-$name"}
 Select-Ui @('Move δ.txt');$entries=RightDrag-Ui 'Move δ.txt' 'move';Choose-Ui $entries '(?i)перемест|move' 'move'
 Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $target 'Move δ.txt')) -and !(Test-Path -LiteralPath (Join-Path $source 'Move δ.txt'))}) 'right-drag-move-removes-only-source'
 Assert-Ui ([IO.File]::ReadAllText((Join-Path $target 'Move δ.txt')) -eq $payloads['Move δ.txt']) 'right-drag-move-preserves-bytes'
 Select-Ui @('Link λ.txt');$entries=RightDrag-Ui 'Link λ.txt' 'link';Choose-Ui $entries '(?i)ярлык|shortcut|link' 'link'
 Assert-Ui (Wait-Ui {@(Get-ChildItem -LiteralPath $target -Filter '*.lnk' -File).Count -eq 1}) 'right-drag-creates-one-real-shortcut'
  $shortcut=Get-ChildItem -LiteralPath $target -Filter '*.lnk' -File|Select-Object -First 1
  $linkShell=New-Object -ComObject Shell.Application;$linkFolder=$linkShell.NameSpace($target);$expected=Join-Path $source 'Link λ.txt'
  # WScript.Shell returns an empty target for a valid Unicode shortcut filename.
  # Resolve through the Shell itself, preserving the filename and exact target.
  $linkReady=Wait-Ui {$entry=$linkFolder.ParseName($shortcut.Name);if(!$entry -or !$entry.IsLink){return $false};$script:resolved=$entry.GetLink.Path;$resolved -ieq $expected}
  Copy-Item -LiteralPath $shortcut.FullName -Destination (Join-Path $out 'created-shortcut.lnk')
  [pscustomobject]@{Shortcut=$shortcut.FullName;Resolver='Shell.Application FolderItem.GetLink.Path';Resolved=$resolved;Expected=$expected;Length=(Get-Item -LiteralPath $shortcut.FullName).Length;SourceContent=[IO.File]::ReadAllText($expected)}|ConvertTo-Json|Set-Content -LiteralPath "$out/shortcut-resolution.json" -Encoding utf8
  Assert-Ui ($linkReady -and $resolved -ieq $expected -and [IO.File]::ReadAllText($expected) -eq $payloads['Link λ.txt']) 'shortcut-resolves-to-original-unicode-path' "resolved=$resolved; expected=$expected"
  Select-Ui @('Cancel μ.txt');$entries=RightDrag-Ui 'Cancel μ.txt' 'cancel';Choose-Ui $entries '(?i)^отменить$|^cancel$' 'cancel'
 Assert-Ui (!(Test-Path -LiteralPath (Join-Path $target 'Cancel μ.txt')) -and [IO.File]::ReadAllText((Join-Path $source 'Cancel μ.txt')) -eq $payloads['Cancel μ.txt']) 'cancel-menu-keeps-source-and-creates-nothing'
 Select-Ui @('Escape ν.txt');$start=SourcePoint-Ui 'Escape ν.txt';$end=TargetPoint-Ui
 [OleInput]::Drag($a,$b,$start.X,$start.Y,$end.X,$end.Y,0,$true,$true)
 Assert-Ui ([OleInput]::NativePopup($runs[0].Id,$runs[1].Id) -eq [intptr]::Zero -and !(Test-Path -LiteralPath (Join-Path $target 'Escape ν.txt')) -and (Test-Path -LiteralPath (Join-Path $source 'Escape ν.txt'))) 'escape-cancels-right-drag-before-menu'
 Assert-Ui (@(Elements-Ui $a|Where-Object {$_.Current.ClassName -eq 'RustExplorer.ContextPopup'}).Count -eq 0) 'right-drag-does-not-open-ordinary-context-menu'
 [OleInput]::Capture($a,"$out/source-after.png");[OleInput]::Capture($b,"$out/target-after.png")
 Assert-Ui ([OleInput]::List($a) -eq [intptr]::Zero -and [OleInput]::List($b) -eq [intptr]::Zero) 'right-drag-keeps-both-native-file-views'
} finally {
 $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
 $open=[OleInput]::NativePopup($(if($runs.Count){$runs[0].Id}else{0}),$(if($runs.Count -gt 1){$runs[1].Id}else{0}));if($open -ne [intptr]::Zero){[OleInput]::Tap(27)}
 foreach($run in $runs){$owned=[OleInput]::Frame($run.Id);if($owned -ne [intptr]::Zero){[void][OleInput]::PostMessage($owned,16,0,0)};if(!$run.WaitForExit(8000)){Stop-Process -Id $run.Id -Force}}
 [OleInput]::Move($previousPoint.X,$previousPoint.Y)
 if([OleInput]::IsWindow($previousForeground)){[void][OleInput]::SetForegroundWindow($previousForeground)}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
