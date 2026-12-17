param([string]$Out=$env:RE_UI_OUT)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'An owned hidden desktop is required'}
if(!$Out){throw 'RE_UI_OUT or Out is required'}
[void][IO.Directory]::CreateDirectory($Out)
$fixture=Join-Path $Out ('Density-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..47){[IO.File]::WriteAllText((Join-Path $fixture ('Document{0:00}.txt' -f $i)),'Owned density probe')}
$h=[intptr]::Zero
$rows=[Collections.Generic.List[object]]::new()
function Elements { @([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)) }
try {
 $advanced=Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'
 [pscustomobject]@{Desktop=[UiNative]::Desktop();UseCompactMode=$advanced.UseCompactMode;OS=[Environment]::OSVersion.VersionString;Scope='Read-only inherited density; no Explorer preferences are changed'}|ConvertTo-Json|Set-Content "$Out/run.json" -Encoding utf8
 $run=Start-Process "$env:WINDIR/explorer.exe" -ArgumentList "/separate,/n,`"$fixture`"" -PassThru
 for($attempt=0;$attempt -lt 60;$attempt++){
  Start-Sleep -Milliseconds 100
  $h=[UiNative]::Frame('CabinetWClass',(Split-Path $fixture -Leaf))
  if($h -ne [intptr]::Zero){break}
 }
 if($h -eq [intptr]::Zero){throw 'Explorer did not create an owned frame on this hidden desktop'}
 [void][UiNative]::MoveWindow($h,0,0,1116,740,$true)
 [UiNative]::Activate($h)
 Start-Sleep -Milliseconds 700
 [UiNative]::Capture($h,"$Out/inherited-initial.png",$false)
 $initial=@(Elements|ForEach-Object {[pscustomobject]@{Name=$_.Current.Name;Type=$_.Current.ControlType.ProgrammaticName;Bounds=$_.Current.BoundingRectangle.ToString();Offscreen=$_.Current.IsOffscreen}})
 $initial|Export-Csv "$Out/initial-tree.csv" -NoTypeInformation -Encoding utf8
 foreach($mode in 4,5,6){
  [UiNative]::Key($h,(48+$mode),@(17,16));Start-Sleep -Milliseconds 350;[UiNative]::ResetKeys($h)
  $all=Elements
  $items=@($all|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -like 'Document*' -and !$_.Current.IsOffscreen})
  if($items.Count -lt 2){throw 'Too few native visible items'}
  $ys=@($items|ForEach-Object {$_.Current.BoundingRectangle.Top}|Sort-Object -Unique)
  $first=$items[0].Current.BoundingRectangle
  $rows.Add([pscustomobject]@{Shortcut=$mode;Compact=$advanced.UseCompactMode;ItemWidth=$first.Width;ItemHeight=$first.Height;RowPitch=($ys[1]-$ys[0]);Visible=$items.Count})
  [UiNative]::Capture($h,"$Out/inherited-$mode.png",$false)
 }
 $rows|Format-Table
} finally {
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){
  try{[UiNative]::ResetKeys($h)}catch{}
  [void][UiNative]::PostMessage($h,16,0,0)
 }
 $rows|Export-Csv "$Out/measurements.csv" -NoTypeInformation -Encoding utf8
 # A routed Explorer launch can belong to a process hosting other windows.
 # Close only our exact hidden frame and retain its small owned fixture as evidence.
}
