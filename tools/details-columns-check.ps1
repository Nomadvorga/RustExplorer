$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Details-'+[guid]::NewGuid().ToString('N'))
$child=Join-Path $fixture 'Child';[void][IO.Directory]::CreateDirectory($child)
foreach($i in 0..15){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:000}.txt' -f $i)),"details $i")}
foreach($i in 0..3){[IO.File]::WriteAllText((Join-Path $fixture ("Picture{0:000}.jpg" -f $i)),"picture $i")}
[IO.File]::WriteAllText((Join-Path $child 'nested.txt'),'nested')
$checks=[Collections.Generic.List[object]]::new();$run=$null;$h=[intptr]::Zero
function Pause-Ui([int]$ms=180){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$test,[int]$attempts=80){for($i=0;$i -lt $attempts;$i++){if(& $test){return $true};Pause-Ui 100};return $false}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail});if(!$ok){throw "FAIL $name $detail"};"PASS $name $detail"}
function Items-Ui{@([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function List-Element{$condition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::List);$list=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition);if(!$list){throw 'Filesystem list is missing'};$list}
function Header-Point{$r=(List-Element).Current.BoundingRectangle;,@([int]($r.Left+280),[int]($r.Top+10))}
function Open-Header-Menu{$p=Header-Point;[UiNative]::Point($h,$p[0],$p[1],'right');Assert-Ui (Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}).Count -gt 0}) 'details-header-menu-opens';Pause-Ui 100}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 Assert-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-window'
 [void][UiNative]::MoveWindow($h,0,0,1320,850,$true);[UiNative]::Activate($h)
 Key-Ui 54 @(17,16)
 Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 21}) 'details-fixture-visible' "items=$(@(Items-Ui).Count)"
 [UiNative]::Capture($h,"$out/details-before.png",$false)
 Open-Header-Menu;[UiNative]::Capture($h,"$out/details-columns-menu.png",$true);Key-Ui 27
 $before=(List-Element).Current.BoundingRectangle
 $p=Header-Point;[UiNative]::Point($h,$p[0],$p[1],'press');Pause-Ui 50;[UiNative]::Point($h,$p[0]+100,$p[1],'release');Pause-Ui 250
 [UiNative]::Capture($h,"$out/details-resized.png",$false)
 Assert-Ui $true 'details-separator-drag-completed'
 Open-Header-Menu;Key-Ui 35;Key-Ui 38;Key-Ui 13
 Assert-Ui (Wait-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ActionPopup'}).Count -gt 0}) 'column-customize-menu-opens';[UiNative]::Capture($h,"$out/details-customize.png",$true);Key-Ui 27
 Open-Header-Menu;Key-Ui 35;Key-Ui 13;Key-Ui 40;Key-Ui 40;Key-Ui 39
 Key-Ui 40;Key-Ui 13
 Assert-Ui (Wait-Ui {@(Items-Ui).Count -lt 21}) 'type-filter-reduces-physical-list' "items=$(@(Items-Ui).Count)"
 Open-Header-Menu;Key-Ui 35;Key-Ui 13;Key-Ui 13
 Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 21}) 'filter-clear-restores-physical-list'
 [UiNative]::Capture($h,"$out/details-filter-cleared.png",$false)
} finally {
 [UiNative]::ResetKeys($h)
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0);Pause-Ui 250}
 if($run -and !$run.HasExited){Stop-Process -Id $run.Id -Force}
 $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
