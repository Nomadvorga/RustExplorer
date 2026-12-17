$ErrorActionPreference='Stop'
if($env:RE_UI_INPUT -ne '1' -or !$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_UI_INPUT=1, RE_EXE and RE_UI_OUT are required'}
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ole-input.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Threading,System.Threading.Thread,System.ComponentModel.Primitives
if([OleInput]::Desktop() -ne 'Default'){throw 'The original drag probe requires the visible desktop'}
[OleInput]::RequireIdle()
$out=$env:RE_UI_OUT;[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('NativeRight-'+[guid]::NewGuid().ToString('N'))
$source=Join-Path $fixture 'Source';$nativeTarget=Join-Path $fixture 'NativeTarget';$rustTarget=Join-Path $fixture 'RustTarget'
foreach($folder in $source,$nativeTarget,$rustTarget){[void][IO.Directory]::CreateDirectory($folder)}
[IO.File]::WriteAllText((Join-Path $source 'Original λ.txt'),'Original right-drag reference')
$shell=New-Object -ComObject Shell.Application;$owned=[Collections.Generic.List[object]]::new();$run=$null;$popup=[intptr]::Zero
$previousForeground=[OleInput]::GetForegroundWindow();$previousPoint=[Drawing.Point]::Empty;[void][OleInput]::GetCursorPos([ref]$previousPoint)
function Pause-Ui([int]$ms=150){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$condition){for($i=0;$i -lt 100;$i++){if(&$condition){return $true};Pause-Ui 100};throw 'The owned reference state did not become ready'}
function Path-Ui($window){try{([uri]$window.LocationURL).LocalPath.TrimEnd('\')}catch{''}}
function Elements-Ui($h){@([System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition))}
function Native-Ui([string]$folder){
 $before=@($shell.Windows()|ForEach-Object {[long]$_.HWND});$shell.Explore($folder)
 $script:found=$null
 [void](Wait-Ui {$script:found=$shell.Windows()|Where-Object {(Path-Ui $_) -ieq $folder -and [long]$_.HWND -notin $before}|Select-Object -First 1;$found})
 $owned.Add($found);$found
}
try{
 $width=[OleInput]::GetSystemMetrics(0);$height=[Math]::Min(800,[OleInput]::GetSystemMetrics(1)-50)
 if($width -lt 1420 -or $height -lt 550){throw 'The reference probe requires room for two owned windows'}
 $explorer=Native-Ui $source;$a=[intptr]([long]$explorer.HWND)
 [int]$sourceProcess=0;[void][OleInput]::GetWindowThreadProcessId($a,[ref]$sourceProcess)
 [OleInput]::Place($a,0,0,700,$height)
 [void](Wait-Ui {$script:item=Elements-Ui $a|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -in @('Original λ.txt','Original λ')}|Select-Object -First 1;$item})
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$rustTarget+'"') -PassThru
 [void](Wait-Ui {$script:rust=[OleInput]::Frame($run.Id);$rust -ne [intptr]::Zero})
 [OleInput]::Place($rust,$width-710,0,700,$height)
 [void](Wait-Ui {Elements-Ui $rust|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}})
 foreach($case in @('explorer-to-rust','explorer-to-explorer')){
  if($case -eq 'explorer-to-explorer'){
   [void][OleInput]::ShowWindow($rust,0);$destination=Native-Ui $nativeTarget;$b=[intptr]([long]$destination.HWND)
   [OleInput]::Place($b,$width-710,0,700,$height)
   [void](Wait-Ui {$script:list=Elements-Ui $b|Where-Object {$_.Current.ClassName -eq 'UIItemsView' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List}|Select-Object -First 1;$list})
  }else{$b=$rust;$list=Elements-Ui $b|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::List -and $_.Current.Name -eq 'Файлы'}|Select-Object -First 1}
  [int]$targetProcess=0;[void][OleInput]::GetWindowThreadProcessId($b,[ref]$targetProcess)
  [OleInput]::Place($a,0,0,700,$height)
  [OleInput]::Activate($a);([System.Windows.Automation.SelectionItemPattern]$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)).Select();Pause-Ui
  $r=$item.Current.BoundingRectangle;$t=$list.Current.BoundingRectangle
  [OleInput]::Drag($a,$b,[int]($r.Left+[Math]::Min(90,$r.Width/2)),[int]($r.Top+$r.Height/2),[int]($t.Left+$t.Width/2),[int]($t.Bottom-80),0,$false,$true)
  [void](Wait-Ui {$script:popup=[OleInput]::NativePopup($sourceProcess,$targetProcess);$popup -ne [intptr]::Zero})
  $entries=@([OleInput]::MenuEntries($popup));$entries|ConvertTo-Json|Set-Content -LiteralPath "$out/$case.json" -Encoding utf8
  [OleInput]::Capture($popup,"$out/$case.png")
  $cancel=@($entries|Where-Object {$_.Enabled -and $_.Text -match '(?i)отмен|cancel'})
  if($cancel.Count -ne 1){throw 'The native Cancel command was not unambiguous'}
  [OleInput]::ChooseMenu($popup,$sourceProcess,$targetProcess,$cancel[0].Position)
  [void](Wait-Ui {[OleInput]::NativePopup($sourceProcess,$targetProcess) -eq [intptr]::Zero})
  Write-Host "$case menu: $(($entries.Text)-join ' | ')"
 }
 if([IO.File]::ReadAllText((Join-Path $source 'Original λ.txt')) -ne 'Original right-drag reference' -or @(Get-ChildItem -LiteralPath $nativeTarget,$rustTarget -File).Count){throw 'Cancelling the native menu changed fixture files'}
}finally{
 if($popup -ne [intptr]::Zero -and [OleInput]::IsWindow($popup)){[OleInput]::Tap(27)}
 foreach($window in $owned){if((Path-Ui $window) -in @($source,$nativeTarget)){$window.Quit()}}
 if($run){$h=[OleInput]::Frame($run.Id);if($h -ne [intptr]::Zero){[void][OleInput]::PostMessage($h,16,0,0)};if(!$run.WaitForExit(8000)){Stop-Process -Id $run.Id -Force}}
 [OleInput]::Move($previousPoint.X,$previousPoint.Y);if([OleInput]::IsWindow($previousForeground)){[void][OleInput]::SetForegroundWindow($previousForeground)}
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
