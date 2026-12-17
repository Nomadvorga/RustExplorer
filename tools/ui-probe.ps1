$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'Isolated desktop required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out 'Components'
[void][IO.Directory]::CreateDirectory($fixture)
foreach($i in 0..23){[IO.File]::WriteAllText((Join-Path $fixture ('Document {0:00}.txt' -f $i)),"Component reference $i`r`n")}
foreach($name in 'Alpha','Beta','Gamma'){[void][IO.Directory]::CreateDirectory((Join-Path $fixture $name))}
$rust=$env:RE_UI_RUST -eq '1'
$run=if($rust){Start-Process $env:RE_EXE -ArgumentList "`"$fixture`"" -PassThru}else{Start-Process "$env:WINDIR/explorer.exe" -ArgumentList "/separate,/n,`"$fixture`"" -PassThru}
$h=[intptr]::Zero
try {
 for($i=0;$i -lt 80;$i++){Start-Sleep -Milliseconds 100;$h=[UiNative]::Frame($(if($rust){'RustExplorerFrame'}else{'CabinetWClass'}),'Components',$(if($rust){$run.Id}else{0}));if($h -ne 0){break}}
 if(!$h){throw 'Missing frame'}
 [void][UiNative]::MoveWindow($h,0,0,$(if($rust){1100}else{1116}),$(if($rust){732}else{740}),$true)
 Start-Sleep -Milliseconds 1000
 "Owner $([UiNative]::Owner($h)) frame $h client $([UiNative]::ClientBounds($h))"
 [UiNative]::Children($h) | ForEach-Object {"$_ $([UiNative]::Class($_)) $([UiNative]::Bounds($_))"}
 $frame=[System.Windows.Automation.AutomationElement]::FromHandle($h)
 $elements=$frame.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
 $elements | ForEach-Object {$c=$_.Current; if(!$c.IsOffscreen){[pscustomobject]@{Name=$c.Name;Id=$c.AutomationId;Class=$c.ClassName;Type=$c.ControlType.ProgrammaticName;Rect=$c.BoundingRectangle.ToString();Handle=$c.NativeWindowHandle;Enabled=$c.IsEnabled}}} | Export-Csv "$out/$(if($rust){'rust'}else{'native'})-tree.csv" -NoTypeInformation -Encoding utf8
 [UiNative]::Capture($h,"$out/$(if($rust){'rust'}else{'native'})-base.png")
 $client=[UiNative]::ClientBounds($h)
 foreach($point in @(@('newtab',268,24),@('back',27,64),@('up',123,64),@('refresh',171,64),@('new',60,112),@('sort',478,112),@('view',618,112),@('more',712,112),@('panel',1040,112),@('search',1000,64),@('caption-close',1076,15))){
  $x=[int]$point[1]+$client.Left;$y=[int]$point[2]+$client.Top
  $target=[UiNative]::Target($h,$x,$y)
  [UiNative]::Activate($h)
  [UiNative]::Point($h,450,400)
  Start-Sleep -Milliseconds 80
  [UiNative]::Point($target,$x,$y)
  Start-Sleep -Milliseconds 1200
  [UiNative]::Capture($h,"$out/$(if($rust){'rust'}else{'native'})-$($point[0]).png")
  $cursor=[Drawing.Point]::Empty;[void][UiNative]::GetCursorPos([ref]$cursor)
  "hover $($point[0]) target=$target $([UiNative]::Class($target)) cursor=$cursor foreground=$([UiNative]::GetForegroundWindow()) under=$([UiNative]::Class([UiNative]::WindowFromPoint($cursor))) popups=$([UiNative]::Popups($h) -join ',')"
 }
 if(!$rust){
  $menu=$elements | Where-Object {$_.Current.AutomationId -eq 'MoreButton'} | Select-Object -First 1
  ([System.Windows.Automation.InvokePattern]$menu.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)).Invoke()
  Start-Sleep -Milliseconds 600
  [UiNative]::Capture($h,"$out/native-menu.png")
  [UiNative]::Popups($h) | ForEach-Object {"popup $_ $([UiNative]::Class($_))";[void][UiNative]::PostMessage($_,256,27,1)}
 }
} finally {
 if($h){[void][UiNative]::PostMessage($h,16,[intptr]::Zero,[intptr]::Zero)}
 if($rust -and !$run.WaitForExit(2500)){$run.Kill()}
}
