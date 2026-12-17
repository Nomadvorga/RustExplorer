$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Undo-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
$h=[intptr]::Zero
$run=$null
try {
 $run=Start-Process $env:RE_EXE -ArgumentList "`"$fixture`"" -PassThru
 for($i=0;$i -lt 80;$i++){Start-Sleep -Milliseconds 100;$h=[UiNative]::Frame('RustExplorerFrame',(Split-Path $fixture -Leaf),$run.Id);if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'Missing frame'}
 [void][UiNative]::MoveWindow($h,0,0,1100,732,$true)
 [UiNative]::Activate($h)
 [UiNative]::Point($h,500,440,'click');Start-Sleep -Milliseconds 700
 [UiNative]::Key($h,78,17,16);Start-Sleep -Milliseconds 700
 [UiNative]::Key($h,27);Start-Sleep -Milliseconds 180
 if(!(Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'))){throw 'New folder was not created'}
 [UiNative]::Point($h,712,112,'click');Start-Sleep -Milliseconds 500
 [UiNative]::Key($h,36);Start-Sleep -Milliseconds 250
 [UiNative]::Capture($h,"$out/undo-keyboard.png")
 [UiNative]::Key($h,13);Start-Sleep -Milliseconds 700
 [UiNative]::Capture($h,"$out/undo-invoked.png")
 foreach($popup in [UiNative]::Popups($h)){
  "Popup $popup $([UiNative]::Class($popup)) $([UiNative]::Title($popup))"
  $element=[System.Windows.Automation.AutomationElement]::FromHandle($popup)
  $element.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object {"$($_.Current.ControlType.ProgrammaticName) $($_.Current.Name)"}
 }
 "Folder still exists: $(Test-Path -LiteralPath (Join-Path $fixture 'Новая папка'))"
} finally {
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(2500)){$run.Kill()}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
