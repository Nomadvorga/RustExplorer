$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('RightClick-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($name in 'One.txt','Two.txt','Третий.txt'){[IO.File]::WriteAllText((Join-Path $fixture $name),"Owned right-click fixture: $name")}
$checks=[Collections.Generic.List[object]]::new();$run=$null;$h=[intptr]::Zero
$env:RE_DIAGNOSTICS=Join-Path $out 'trace.txt'
function Pause-Ui([int]$ms=120){Start-Sleep -Milliseconds $ms}
function Assert-Ui([bool]$value,[string]$name,[string]$detail=''){
 $checks.Add([pscustomobject]@{Check=$name;Passed=$value;Detail=$detail})
 if(!$value){throw "$name $detail"};Write-Host "PASS $name $detail"
}
function Wait-Ui([scriptblock]$condition){for($attempt=0;$attempt -lt 80;$attempt++){if(&$condition){return $true};Pause-Ui 100};$false}
function Items-Ui {
 @([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem})
}
function Item-Ui([string]$name){Items-Ui|Where-Object {$_.Current.Name -eq $name}|Select-Object -First 1}
function Selected-Ui {@(Items-Ui|Where-Object {([System.Windows.Automation.SelectionItemPattern]$_.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Current.IsSelected}|ForEach-Object {$_.Current.Name}|Sort-Object)}
function Key-Ui([int]$key){[UiNative]::Key($h,$key);Pause-Ui;[UiNative]::ResetKeys($h)}
function Point-Ui([string]$name){$r=(Item-Ui $name).Current.BoundingRectangle;[Drawing.Point]::new([int]$r.Left+70,[int]$r.Top+10)}
function Mouse-Ui([uint32]$message,[int]$flags,$point){$r=[UiNative]::ClientBounds($h);$xy=(($point.Y-$r.Top) -shl 16) -bor (($point.X-$r.Left) -band 65535);[void][UiNative]::PostMessage($h,$message,$flags,$xy);Pause-Ui}
function Menu-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'})}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 Assert-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-right-click-window'
 [void][UiNative]::MoveWindow($h,0,0,1200,800,$true);[UiNative]::Activate($h)
 Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 3}) 'all-real-files-visible'
 (Item-Ui 'One.txt').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
 (Item-Ui 'Two.txt').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection()
 $point=Point-Ui 'Two.txt';Mouse-Ui 516 2 $point
 Assert-Ui (((Selected-Ui)-join ',') -eq 'One.txt,Two.txt') 'right-button-down-keeps-selected-group'
 Mouse-Ui 512 2 ([Drawing.Point]::new($point.X+1,$point.Y+1))
 Mouse-Ui 517 0 $point
 Assert-Ui (Wait-Ui {@(Menu-Ui).Count -eq 1}) 'ordinary-right-click-opens-one-context-menu'
 Assert-Ui (((Selected-Ui)-join ',') -eq 'One.txt,Two.txt') 'context-menu-preserves-complete-selection'
 [UiNative]::Capture($h,"$out/group-context.png",$true);Key-Ui 27
 Assert-Ui (Wait-Ui {@(Menu-Ui).Count -eq 0}) 'escape-dismisses-context-menu'
 $point=Point-Ui 'Третий.txt';Mouse-Ui 516 2 $point
 Assert-Ui (((Selected-Ui)-join ',') -eq 'Третий.txt') 'right-click-selects-new-file-before-menu'
 Mouse-Ui 517 0 $point
 Assert-Ui (Wait-Ui {@(Menu-Ui).Count -eq 1}) 'new-file-context-menu-opens'
 Key-Ui 27
 $list=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1
 $r=$list.Current.BoundingRectangle;$point=[Drawing.Point]::new([int]$r.Left+70,[int]$r.Bottom-60)
 Mouse-Ui 516 2 $point;Mouse-Ui 517 0 $point
 Assert-Ui (Wait-Ui {@(Menu-Ui).Count -eq 1}) 'background-right-click-opens-context-menu'
 Assert-Ui ((Selected-Ui).Count -eq 0) 'background-context-clears-file-selection'
 Key-Ui 27
 Assert-Ui (!(Get-Content -LiteralPath "$out/trace.txt" -Raw).Contains('Files: drag source begin')) 'small-pointer-movement-does-not-start-ole-transfer'
 Assert-Ui ([UiNative]::List($h) -eq [intptr]::Zero) 'context-clicks-keep-native-view'
} finally {
 if($h -ne [intptr]::Zero){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0);Pause-Ui 300}
 if($run -and !$run.HasExited){Stop-Process -Id $run.Id -Force}
 $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
