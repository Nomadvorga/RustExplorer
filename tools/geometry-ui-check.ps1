param([string]$Reference='C:\Users\PC\RustExplorer-References\parity-20261217\zoom\native-all')
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'Hidden RustParity desktop required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and external RE_UI_OUT required'}
$outPath=[IO.Path]::GetFullPath($env:RE_UI_OUT)
$repo=Split-Path $PSScriptRoot -Parent
if($outPath.StartsWith(($repo.TrimEnd('\')+'\'),[StringComparison]::OrdinalIgnoreCase)){throw 'Evidence must be external'}
[void][IO.Directory]::CreateDirectory("$outPath/frames")
$fixture=Join-Path $outPath ('Geometry-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($name in 'A00','A01'){[void][IO.Directory]::CreateDirectory((Join-Path $fixture $name))}
$bitmap=[Drawing.Bitmap]::new(512,512);$graphics=[Drawing.Graphics]::FromImage($bitmap)
try{$graphics.Clear([Drawing.Color]::FromArgb(255,239,17,181));$bitmap.Save("$fixture/B00.png",[Drawing.Imaging.ImageFormat]::Png)}finally{$graphics.Dispose();$bitmap.Dispose()}
foreach($i in 0..47){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:00}.txt' -f $i)),'Owned async geometry fixture')}
$states=@(Import-Csv "$Reference/measurements.csv"|Group-Object State|ForEach-Object{$_.Group[0]})
$checks=[Collections.Generic.List[object]]::new();$h=[intptr]::Zero;$run=$null
function GeometryElements {[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)}
function GeometryList {GeometryElements|Where-Object{$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1}
function GeometrySetting {
 if(!(Test-Path 'HKCU:\Software\RustExplorer\FolderViews')){return $null}
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews'
 foreach($name in $key.GetValueNames()){
  $bytes=$key.GetValue($name)
  if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24) -eq $fixture.ToLowerInvariant().TrimEnd('\')){return [pscustomobject]@{Mode=[BitConverter]::ToInt32($bytes,8);Size=[BitConverter]::ToInt32($bytes,12)}}
 }
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 for($i=0;$i -lt 100;$i++){Start-Sleep -Milliseconds 100;$h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'Owned application frame missing'}
 [UiNative]::Activate($h);[void][UiNative]::MoveWindow($h,0,0,1116,740,$true);Start-Sleep -Milliseconds 1000
 $bounds=(GeometryList).Current.BoundingRectangle;$frame=[UiNative]::Bounds($h)
 [void][UiNative]::MoveWindow($h,0,0,($frame.Width+[int]$states[0].ListWidth-[int]$bounds.Width),($frame.Height+[int]$states[0].ListHeight-[int]$bounds.Height),$true)
 Start-Sleep -Milliseconds 200
 foreach($state in $states){
  [UiNative]::Key($h,(48+[int]$state.Shortcut),@(17,16));Start-Sleep -Milliseconds 120;[UiNative]::ResetKeys($h)
  $lr=(GeometryList).Current.BoundingRectangle
  for($i=0;$i -lt [int]$state.Step;$i++){
   $delta=if($state.Direction -eq 'up'){120}else{-120}
   [void][UiNative]::PostMessage($h,522,(($delta-shl 16)-bor 8),((([int]$lr.Top+150)-shl 16)-bor ([int]$lr.Left+200)))
   Start-Sleep -Milliseconds 20
  }
  Start-Sleep -Milliseconds 350
  $setting=GeometrySetting
  if(!$setting -or $setting.Mode -ne [int]$state.Mode -or $setting.Size -ne [int]$state.Size){throw "Input transition failed: expected=$($state.State) actual=$($setting.Mode)-$($setting.Size)"}
  $all=GeometryElements;$list=$all|Where-Object{$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1
  $lr=$list.Current.BoundingRectangle
  $items=@($all|Where-Object{$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and !$_.Current.IsOffscreen})
  $native=Get-Content -Raw "$Reference/$($state.State)-geometry.json"|ConvertFrom-Json
  $maximum=0.;$compared=0
  foreach($item in $items){
   $expected=$native.Items|Where-Object{$_.Name -eq $item.Current.Name -and $_.Rect.Width -gt 0 -and $_.Rect.Height -gt 0}|Select-Object -First 1
   if(!$expected){continue}
   $left=[Math]::Max($expected.Rect.X,$native.List.X);$top=[Math]::Max($expected.Rect.Y,$native.List.Y)
   $right=[Math]::Min($expected.Rect.X+$expected.Rect.Width,$native.List.X+$native.List.Width);$bottom=[Math]::Min($expected.Rect.Y+$expected.Rect.Height,$native.List.Y+$native.List.Height)
   if($right -le $left -or $bottom -le $top){continue}
   $r=$item.Current.BoundingRectangle
   foreach($difference in @(($r.X-$lr.X-($left-$native.List.X)),($r.Y-$lr.Y-($top-$native.List.Y)),($r.Width-($right-$left)),($r.Height-($bottom-$top)))){$maximum=[Math]::Max($maximum,[Math]::Abs($difference))}
   $compared++
  }
  $passed=$maximum -le 1 -and $compared -gt 0
  $checks.Add([pscustomobject]@{State=$state.State;Mode=$setting.Mode;Size=$setting.Size;Passed=$passed;Compared=$compared;MaximumDifference=$maximum})
  [UiNative]::Capture($h,"$outPath/frames/$($state.State).png",$false)
  if(!$passed){throw "Native application geometry failed $($state.State): max=$maximum compared=$compared"}
 }
 "PASS $($checks.Count) actual application native geometry states"
}finally{
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()}
 $checks|Export-Csv "$outPath/checks.csv" -NoTypeInformation -Encoding utf8
 if(Test-Path 'HKCU:\Software\RustExplorer\FolderViews'){
  $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews'
  foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24) -eq $fixture.ToLowerInvariant().TrimEnd('\')){Remove-ItemProperty 'HKCU:\Software\RustExplorer\FolderViews' -Name $name}}
 }
}
