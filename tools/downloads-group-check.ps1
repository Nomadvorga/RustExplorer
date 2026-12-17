$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$downloads=([activator]::CreateInstance([type]::GetTypeFromProgID('Shell.Application'))).Namespace('shell:Downloads').Self.Path
if(!$downloads){throw 'Downloads path is unavailable'}
$fixture=Join-Path $downloads ('RustExplorer-Group-'+[guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($fixture)|Out-Null
$today=[datetime]::Now.Date.AddHours(12)
$yesterday=[datetime]::Now.Date.AddDays(-1).AddHours(12)
function New-File([string]$name,[datetime]$time){$path=Join-Path $fixture $name;[IO.File]::WriteAllText($path,$name);[IO.File]::SetLastWriteTime($path,$time)}
New-File 'Today-file.txt' $today
New-File 'Yesterday-file.txt' $yesterday
$todayFolder=Join-Path $fixture 'Today-folder';[IO.Directory]::CreateDirectory($todayFolder)|Out-Null;[IO.Directory]::SetLastWriteTime($todayFolder,$today)
$yesterdayFolder=Join-Path $fixture 'Yesterday-folder';[IO.Directory]::CreateDirectory($yesterdayFolder)|Out-Null;[IO.Directory]::SetLastWriteTime($yesterdayFolder,$yesterday)
$checks=[Collections.Generic.List[object]]::new();$run=$null;$h=[intptr]::Zero
function Pause-Ui([int]$ms=180){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$test,[int]$attempts=100){for($i=0;$i -lt $attempts;$i++){if(& $test){return $true};Pause-Ui 100};return $false}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail});if(!$ok){throw "FAIL $name $detail"};"PASS $name $detail"}
function Items-Ui{@([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
try {
  $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
  Assert-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-window'
  [void][UiNative]::MoveWindow($h,0,0,1320,850,$true);[UiNative]::Activate($h)
  Key-Ui 54 @(17,16)
  Assert-Ui (Wait-Ui {@(Items-Ui).Count -eq 4}) 'downloads-group-fixture-visible' "items=$(@(Items-Ui).Count)"
  [UiNative]::Capture($h,"$out/downloads-grouped.png",$false)
  $names=@(Items-Ui|ForEach-Object {$_.Current.Name})
  Assert-Ui (($names -contains 'Today-file.txt') -and ($names -contains 'Yesterday-file.txt')) 'group-fixture-names-visible' ($names -join '|')
  Assert-Ui (Test-Path "$out/downloads-grouped.png") 'group-capture-written'
} finally {
  [UiNative]::ResetKeys($h)
  if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0);Pause-Ui 250}
  if($run -and !$run.HasExited){Stop-Process -Id $run.Id -Force}
  $checks|Export-Csv -LiteralPath "$out/checks.csv" -NoTypeInformation -Encoding utf8
  if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
