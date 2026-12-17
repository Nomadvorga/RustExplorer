$ErrorActionPreference='Stop'
if($env:RE_UI_INPUT -ne '1'){throw 'RE_UI_INPUT=1 explicitly enables the authorized visible-desktop OLE test'}
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ole-input.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Threading,System.Threading.Thread,System.ComponentModel.Primitives
if([OleInput]::Desktop() -ne 'Default'){throw 'The OLE pointer test requires the visible Default desktop'}
[OleInput]::RequireIdle()
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Drag-'+[guid]::NewGuid().ToString('N'))
$source=Join-Path $fixture 'RustSource';$copies=Join-Path $fixture 'RustCopies';$nested=Join-Path $source 'FolderDrop'
$external=Join-Path $fixture 'ExplorerSource';$externalTarget=Join-Path $fixture 'ExplorerTarget'
foreach($folder in $source,$copies,$nested,$external,$externalTarget){[void][IO.Directory]::CreateDirectory($folder)}
[IO.File]::WriteAllText((Join-Path $source 'First α.txt'),'First real pointer transfer')
[IO.File]::WriteAllText((Join-Path $source 'Другой β.txt'),'Second real pointer transfer')
[IO.File]::WriteAllText((Join-Path $external 'From Explorer γ.txt'),'Incoming Explorer transfer')
$checks=[Collections.Generic.List[object]]::new();$runs=[Collections.Generic.List[Diagnostics.Process]]::new();$explorer=$null
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
$previousForeground=[OleInput]::GetForegroundWindow();$previousPoint=[Drawing.Point]::Empty;[void][OleInput]::GetCursorPos([ref]$previousPoint)
function Pause-Ui([int]$ms=150){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$value,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$value;Detail=$detail});if(!$value){throw "$name $detail"};Write-Host "PASS $name $detail"}
function Wait-Ui([scriptblock]$condition){for($attempt=0;$attempt -lt 100;$attempt++){if(&$condition){return $true};Pause-Ui 100};return $false}
function Elements-Ui($owner){@([System.Windows.Automation.AutomationElement]::FromHandle($owner).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition))}
function Item-Ui($owner,[string]$name){Elements-Ui $owner|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -in @($name,[IO.Path]::GetFileNameWithoutExtension($name))}|Select-Object -First 1}
function FileList-Ui($owner){Elements-Ui $owner|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1}
function Select-Ui($owner,[string[]]$names){
 [OleInput]::Activate($owner)
 foreach($index in 0..($names.Count-1)){$item=Item-Ui $owner $names[$index];if(!$item){throw "Missing owned file: $($names[$index])"};$pattern=[System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern);if($index -eq 0){$pattern.Select()}else{$pattern.AddToSelection()}}
 Pause-Ui
}
function Point-Ui($owner,[string]$name){$bounds=(Item-Ui $owner $name).Current.BoundingRectangle;[Drawing.Point]::new([int]$bounds.Left+[Math]::Min(90,[int]$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2))}
function Background-Ui($owner){$bounds=(FileList-Ui $owner).Current.BoundingRectangle;[Drawing.Point]::new([int]$bounds.Left+140,[int]$bounds.Bottom-90)}
function Drag-Ui($from,$to,$start,$end,[int]$modifier=17,[bool]$cancel=$false){[OleInput]::Drag($from,$to,$start.X,$start.Y,$end.X,$end.Y,$modifier,$cancel);Pause-Ui 250}
function Explorer-Path($window){try{([uri]$window.LocationURL).LocalPath.TrimEnd('\')}catch{''}}
function Native-List-Ui($owner){Elements-Ui $owner|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.ClassName -eq 'UIItemsView' -and $_.Current.BoundingRectangle.Width -gt 80 -and $_.Current.BoundingRectangle.Height -gt 100}|Sort-Object {$_.Current.BoundingRectangle.Width*$_.Current.BoundingRectangle.Height} -Descending|Select-Object -First 1}
try {
 $width=[OleInput]::GetSystemMetrics(0);$height=[OleInput]::GetSystemMetrics(1)
 if($width -lt 1420 -or $height -lt 600){throw 'This physical test requires space for two separate owned windows (at least 1420x600)'}
 foreach($folder in $source,$copies){$run=Start-Process $env:RE_EXE -ArgumentList ('"'+$folder+'"') -PassThru;$runs.Add($run)}
 $a=[intptr]::Zero;$b=[intptr]::Zero
 Assert-Ui (Wait-Ui {$script:a=[OleInput]::Frame($runs[0].Id);$script:b=[OleInput]::Frame($runs[1].Id);$a -ne [intptr]::Zero -and $b -ne [intptr]::Zero}) 'two-owned-rust-windows'
  [OleInput]::Place($a,0,0,700,[Math]::Min(800,$height-50))
  [OleInput]::Place($b,$width-710,0,700,[Math]::Min(800,$height-50))
 Assert-Ui (Wait-Ui {(Item-Ui $a 'First α.txt') -and (Item-Ui $a 'Другой β.txt') -and (FileList-Ui $b)}) 'owned-source-and-target-ready'
 Select-Ui $a @('First α.txt','Другой β.txt')
 Drag-Ui $a $b (Point-Ui $a 'First α.txt') (Background-Ui $b)
 Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $copies 'First α.txt')) -and (Test-Path -LiteralPath (Join-Path $copies 'Другой β.txt'))}) 'physical-ctrl-drag-copies-complete-selection'
 Assert-Ui ([IO.File]::ReadAllText((Join-Path $copies 'First α.txt')) -eq 'First real pointer transfer' -and [IO.File]::ReadAllText((Join-Path $copies 'Другой β.txt')) -eq 'Second real pointer transfer' -and (Test-Path -LiteralPath (Join-Path $source 'First α.txt')) -and (Test-Path -LiteralPath (Join-Path $source 'Другой β.txt'))) 'physical-copy-preserves-unicode-paths-and-source-bytes'
 Assert-Ui (Wait-Ui {(Item-Ui $b 'First α.txt') -and (Item-Ui $a 'FolderDrop')}) 'copied-files-appear-through-live-model'
 Select-Ui $b @('First α.txt')
 Drag-Ui $b $a (Point-Ui $b 'First α.txt') (Point-Ui $a 'FolderDrop') 16
 Assert-Ui (Wait-Ui {(Test-Path -LiteralPath (Join-Path $nested 'First α.txt')) -and !(Test-Path -LiteralPath (Join-Path $copies 'First α.txt'))}) 'physical-shift-drag-moves-into-folder-item'
 Assert-Ui ([IO.File]::ReadAllText((Join-Path $nested 'First α.txt')) -eq 'First real pointer transfer') 'folder-item-drop-preserves-file-content'
 [OleInput]::Capture($a,(Join-Path $out 'rust-folder-drop.png'))

 $shell=New-Object -ComObject Shell.Application
 $before=@($shell.Windows()|ForEach-Object {[long]$_.HWND})
 $shell.Explore($external)
 Assert-Ui (Wait-Ui {$script:explorer=$shell.Windows()|Where-Object {(Explorer-Path $_) -ieq $external -and [long]$_.HWND -notin $before}|Select-Object -First 1;$null -ne $explorer}) 'new-owned-windows-explorer-fixture'
 $native=[intptr]([long]$explorer.HWND)
 [void][OleInput]::ShowWindow($a,0)
  [OleInput]::Place($native,0,0,700,[Math]::Min(800,$height-50))
 Assert-Ui (Wait-Ui {Item-Ui $native 'From Explorer γ.txt'}) 'explorer-exposes-real-fixture-file'
 Select-Ui $native @('From Explorer γ.txt')
 Drag-Ui $native $b (Point-Ui $native 'From Explorer γ.txt') (Background-Ui $b)
 Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $copies 'From Explorer γ.txt')}) 'physical-explorer-to-rust-drop'
 Assert-Ui ([IO.File]::ReadAllText((Join-Path $copies 'From Explorer γ.txt')) -eq 'Incoming Explorer transfer' -and (Test-Path -LiteralPath (Join-Path $external 'From Explorer γ.txt'))) 'incoming-explorer-copy-preserves-bytes-and-source'
  $explorer.Navigate2($externalTarget)
  Assert-Ui (Wait-Ui {(Explorer-Path $explorer) -ieq $externalTarget -and $explorer.Document.Folder.Self.Path -ieq $externalTarget -and (Native-List-Ui $native)}) 'owned-explorer-destination-ready'
  Select-Ui $b @('Другой β.txt')
   $nativeBounds=(Native-List-Ui $native).Current.BoundingRectangle;$nativePoint=[Drawing.Point]::new([int]($nativeBounds.Left+$nativeBounds.Width/2),[int]$nativeBounds.Bottom-90)
  [OleInput]::Capture($native,(Join-Path $out 'explorer-before-outgoing.png'))
  Elements-Ui $native|ForEach-Object {[pscustomobject]@{Name=$_.Current.Name;Type=$_.Current.ControlType.ProgrammaticName;Class=$_.Current.ClassName;AutomationId=$_.Current.AutomationId;Bounds=$_.Current.BoundingRectangle.ToString()}}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $out 'explorer-before-outgoing.json') -Encoding utf8
  [pscustomobject]@{NativePoint=$nativePoint;NativeBounds=$nativeBounds;ExplorerPath=(Explorer-Path $explorer);DocumentPath=$explorer.Document.Folder.Self.Path;SourcePoint=(Point-Ui $b 'Другой β.txt')}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $out 'outgoing-endpoints.json') -Encoding utf8
  Drag-Ui $b $native (Point-Ui $b 'Другой β.txt') $nativePoint
  [OleInput]::Capture($native,(Join-Path $out 'explorer-after-outgoing.png'))
 Assert-Ui (Wait-Ui {Test-Path -LiteralPath (Join-Path $externalTarget 'Другой β.txt')}) 'physical-rust-to-explorer-drop'
 Assert-Ui ([IO.File]::ReadAllText((Join-Path $externalTarget 'Другой β.txt')) -eq 'Second real pointer transfer' -and (Test-Path -LiteralPath (Join-Path $copies 'Другой β.txt'))) 'outgoing-explorer-copy-preserves-bytes-and-source'
 [IO.File]::WriteAllText((Join-Path $copies 'Cancel only δ.txt'),'Must survive cancelled drag')
 Assert-Ui (Wait-Ui {Item-Ui $b 'Cancel only δ.txt'}) 'cancel-fixture-visible'
 Select-Ui $b @('Cancel only δ.txt')
 Drag-Ui $b $native (Point-Ui $b 'Cancel only δ.txt') $nativePoint 17 $true
 Assert-Ui ((Test-Path -LiteralPath (Join-Path $copies 'Cancel only δ.txt')) -and !(Test-Path -LiteralPath (Join-Path $externalTarget 'Cancel only δ.txt'))) 'physical-escape-cancels-transfer'
 [OleInput]::Capture($b,(Join-Path $out 'rust-incoming-and-cancel.png'))
 [OleInput]::Capture($native,(Join-Path $out 'explorer-outgoing-result.png'))
 Assert-Ui ([OleInput]::List($b) -eq [intptr]::Zero) 'drag-transfer-keeps-native-model-without-shell-list'
} finally {
 $checks|Export-Csv -LiteralPath (Join-Path $out 'checks.csv') -NoTypeInformation -Encoding utf8
 if($explorer -and (Explorer-Path $explorer) -in @($external,$externalTarget)){$explorer.Quit()}
 foreach($run in $runs){$owned=[OleInput]::Frame($run.Id);if($owned -ne [intptr]::Zero){[void][OleInput]::PostMessage($owned,16,0,0)};if(!$run.WaitForExit(8000)){Stop-Process -Id $run.Id -Force}}
 [OleInput]::Move($previousPoint.X,$previousPoint.Y)
 if([OleInput]::IsWindow($previousForeground)){[void][OleInput]::SetForegroundWindow($previousForeground)}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
