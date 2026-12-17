$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Views-'+[guid]::NewGuid().ToString('N'))
$paths=@((Join-Path $fixture 'Large'),(Join-Path $fixture 'Small'))
foreach($path in $paths){[void][IO.Directory]::CreateDirectory($path);foreach($i in 0..11){[IO.File]::WriteAllText((Join-Path $path ('Document{0:00}.txt' -f $i)),'Owned view preference fixture')}}
$h=[intptr]::Zero;$run=$null;$checks=[Collections.Generic.List[object]]::new()
function Pause-Ui([int]$ms=240){Start-Sleep -Milliseconds $ms}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
function Assert-Ui([bool]$ok,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$ok;Detail=$detail});if(!$ok){throw "FAIL $name $detail"};"PASS $name $detail"}
function Setting-Ui([string]$path){
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews'
 foreach($name in $key.GetValueNames()){
  $bytes=$key.GetValue($name)
  if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24) -eq $path.ToLowerInvariant().TrimEnd('\')){
   return [pscustomobject]@{Name=$name;Mode=[BitConverter]::ToInt32($bytes,8);Size=[BitConverter]::ToInt32($bytes,12)}
  }
 }
}
function Items-Ui {
 @([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -like 'Document*' -and !$_.Current.IsOffscreen})
}
function Bounds-Ui {
 for($wait=0;$wait -lt 50;$wait++){$items=@(Items-Ui);if($items.Count){return $items[0].Current.BoundingRectangle};Pause-Ui 100}
 throw 'Owned folder items are missing'
}
function Navigate-Ui([string]$path){
 Key-Ui 76 @(17);Key-Ui 65 @(17);[UiNative]::Type($path);Key-Ui 13
 for($wait=0;$wait -lt 50;$wait++){Pause-Ui 100;if([UiNative]::Title($h) -like ((Split-Path $path -Leaf)+'*')){break}}
 Pause-Ui 1200
}
function Start-Ui([string]$path){
 $script:run=Start-Process $env:RE_EXE -ArgumentList ('"'+$path+'"') -PassThru
 for($wait=0;$wait -lt 100;$wait++){Pause-Ui 100;$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'Owned window not found'}
 [void][UiNative]::MoveWindow($h,0,0,1100,732,$true);[UiNative]::Activate($h);Pause-Ui 1400
}
function Stop-Ui {
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()};$script:h=[intptr]::Zero;$script:run=$null
}
try {
 Start-Ui $paths[0]
 Key-Ui 50 @(17,16)
 [void][UiNative]::PostMessage($h,522,((120-shl 16)-bor 8),((400-shl 16)-bor 700));Pause-Ui 1400
 $large=Bounds-Ui;$largeSetting=Setting-Ui $paths[0]
 Assert-Ui ($largeSetting.Mode -eq 1 -and $largeSetting.Size -gt 96) 'large-folder-saves-wheel-zoom' ($largeSetting|ConvertTo-Json -Compress)
 [UiNative]::Capture($h,"$out/large.png",$false)
 Navigate-Ui $paths[1];Key-Ui 51 @(17,16);Pause-Ui 1400
 $small=Bounds-Ui;$smallSetting=Setting-Ui $paths[1]
 Assert-Ui ($smallSetting.Mode -eq 1 -and $smallSetting.Size -eq 48) 'small-folder-saves-independent-size' ($smallSetting|ConvertTo-Json -Compress)
 Assert-Ui ($large.Height -gt $small.Height) 'folders-have-different-real-item-sizes' "large=$large small=$small"
 Navigate-Ui $paths[0];$returned=Bounds-Ui
 Assert-Ui ([Math]::Abs($returned.Height-$large.Height) -le 1 -and [Math]::Abs($returned.Width-$large.Width) -le 1) 'navigation-restores-large-folder' "$returned"
 [UiNative]::Capture($h,"$out/large-returned.png",$false)
 Navigate-Ui $paths[1];$returned=Bounds-Ui
 Assert-Ui ([Math]::Abs($returned.Height-$small.Height) -le 1 -and [Math]::Abs($returned.Width-$small.Width) -le 1) 'navigation-restores-small-folder' "$returned"
 Stop-Ui
 Start-Ui $paths[0];$returned=Bounds-Ui
 Assert-Ui ([Math]::Abs($returned.Height-$large.Height) -le 1 -and [Math]::Abs($returned.Width-$large.Width) -le 1) 'restart-restores-large-folder' "$returned"
 Navigate-Ui $paths[1];$returned=Bounds-Ui
 Assert-Ui ([Math]::Abs($returned.Height-$small.Height) -le 1 -and [Math]::Abs($returned.Width-$small.Width) -le 1) 'restart-restores-small-folder' "$returned"
 [UiNative]::Capture($h,"$out/small-restarted.png",$false)
}finally{
 Stop-Ui
 $checks|Export-Csv "$out/checks.csv" -NoTypeInformation -Encoding utf8
 foreach($path in $paths){$entry=Setting-Ui $path;if($entry){Remove-ItemProperty 'HKCU:\Software\RustExplorer\FolderViews' -Name $entry.Name};foreach($i in 0..11){Remove-Item -LiteralPath (Join-Path $path ('Document{0:00}.txt' -f $i)) -Force};Remove-Item -LiteralPath $path}
 Remove-Item -LiteralPath $fixture
}
