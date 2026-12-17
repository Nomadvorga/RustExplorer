$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'An owned hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
$fixture=Join-Path $out ('App-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
$image=Join-Path $fixture 'Image.png'
$bitmap=[Drawing.Bitmap]::new(96,64)
try {$graphics=[Drawing.Graphics]::FromImage($bitmap);try{$graphics.Clear([Drawing.Color]::CornflowerBlue);$graphics.FillRectangle([Drawing.Brushes]::Red,0,0,24,24)}finally{$graphics.Dispose()};$bitmap.Save($image,[Drawing.Imaging.ImageFormat]::Png)}finally{$bitmap.Dispose()}
[IO.File]::WriteAllText((Join-Path $fixture 'Note.txt'),'Owned disabled-context fixture')
$hash=(Get-FileHash -LiteralPath $image -Algorithm SHA256).Hash
$env:RE_DIAGNOSTICS=Join-Path $out 'app-trace.txt'
$checks=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$run=$null;$script:contextRows=@();$script:menu=[intptr]::Zero;$script:stripFirst=$false
function Pause-Ui([int]$ms=180){Start-Sleep -Milliseconds $ms}
function Wait-Ui([scriptblock]$test,[int]$attempts=100){for($wait=0;$wait -lt $attempts;$wait++){if(& $test){return $true};Pause-Ui 100};return $false}
function Check-Ui([bool]$value,[string]$name,[string]$detail=''){$checks.Add([pscustomobject]@{Check=$name;Passed=$value;Detail=$detail;Desktop=[UiNative]::Desktop()});if(!$value){throw "FAIL $name $detail"};"PASS $name $detail"}
function Key-Ui([int]$key){[UiNative]::Key($h,$key);Pause-Ui;[UiNative]::ResetKeys($h)}
function Item-Ui([string]$name){[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq $name}|Select-Object -First 1}
function Menus-Ui {@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'})}
function Open-Ui([string]$name){
 $item=Item-Ui $name;if(!$item){throw "File item missing: $name"}
 $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select();$item.SetFocus();[UiNative]::FocusControl($h);Pause-Ui
 Key-Ui 93
 Check-Ui (Wait-Ui {@(Menus-Ui).Count -eq 1}) "context-$name"
 $script:menu=@(Menus-Ui)[0]
 $lines=@(Get-Content -LiteralPath $env:RE_DIAGNOSTICS);$begin=0
 for($i=0;$i -lt $lines.Count;$i++){if($lines[$i] -match 'Context: begin'){$begin=$i}}
 $script:contextRows=@($lines[$begin..($lines.Count-1)]|ForEach-Object {
  if($_ -match 'Context row: (.*?) \| (.*?) \| (.*?) \| disabled=(true|false)$'){
   [pscustomobject]@{Id=$Matches[1];Title=$Matches[2];Children=$Matches[3];Disabled=$Matches[4] -eq 'true'}
  }
 })
 Check-Ui ($script:contextRows.Count -gt 0) "context-rows-$name"
 $bodyHeight=0
 foreach($row in $script:contextRows){$bodyHeight+=if(!$row.Title){9}elseif($row.Id -eq 'more'){40}else{32}}
 $height=[UiNative]::Bounds($script:menu).Height
 # These hidden desktops use 96 DPI. Both placements have the same body indices.
 Check-Ui (($height-$bodyHeight) -in @(67,71)) "context-layout-$name" "height=$height body=$bodyHeight"
 $script:stripFirst=($height-$bodyHeight) -eq 67
 [UiNative]::Capture($h,"$out/app-$name.png")
}
function Choose-Ui([scriptblock]$predicate){
 $enabled=@($script:contextRows|Where-Object {$_.Title -and !$_.Disabled})
 $target=-1;for($i=0;$i -lt $enabled.Count;$i++){if(& $predicate $enabled[$i]){$target=$i;break}}
 if($target -lt 0){throw 'Live enabled dispatch target missing'}
 if($script:stripFirst){Key-Ui 35;for($i=$enabled.Count-1;$i -gt $target;$i--){Key-Ui 38}}
 else {Key-Ui 36;for($i=0;$i -lt $target;$i++){Key-Ui 40}}
 $enabled[$target]
}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 Check-Ui (Wait-Ui {$script:h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);$h -ne [intptr]::Zero}) 'owned-app-window'
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true);[UiNative]::Activate($h)
 Check-Ui (Wait-Ui {[bool](Item-Ui 'Image.png')}) 'native-image-file'
 Open-Ui 'Image.png'
 $installed=@(Import-Csv -Delimiter "`t" -LiteralPath "$out/installed-commands.tsv"|Where-Object {$_.disabled -eq 'true'})
 foreach($entry in $installed){Check-Ui ([bool]($script:contextRows|Where-Object {$_.Title -eq $entry.title -and $_.Disabled})) 'installed-disabled-command-visible' "$($entry.class) $($entry.title)"}
 $targets=@($script:contextRows|Where-Object {$_.Disabled -and $_.Title})
 Check-Ui ($targets.Count -ge $installed.Count) 'disabled-state-retained' "installed=$($installed.Count) rendered=$($targets.Count)"
 foreach($target in $targets){
  $y=if($script:stripFirst){63}else{4}
  foreach($row in $script:contextRows){if([object]::ReferenceEquals($row,$target)){break};$y+=if(!$row.Title){9}elseif($row.Id -eq 'more'){40}else{32}}
  $point=(($y+16) -shl 16) -bor 100
  foreach($message in 512,513,514,516,517){[void][UiNative]::PostMessage($script:menu,$message,0,$point);Pause-Ui 100}
  Check-Ui ((@(Menus-Ui).Count -eq 1) -and (@(Menus-Ui)[0] -eq $script:menu)) 'disabled-mouse-keeps-menu-open' $target.Title
 }
 [UiNative]::Capture($h,"$out/app-disabled-mouse.png")
 $chosen=Choose-Ui {param($row)$row.Title -match '^Повернуть вправо|^Rotate right'}
 [UiNative]::Capture($h,"$out/app-rotation-selected.png");Key-Ui 13
 Check-Ui (Wait-Ui {(Get-FileHash -LiteralPath $image -Algorithm SHA256).Hash -ne $hash}) 'live-rotation-invokes-original-handler' $chosen.Id
 Open-Ui 'Note.txt'
 $chosen=Choose-Ui {param($row)$row.Title -match '^Сжать до|^Compress to'}
 Key-Ui 39
 Check-Ui (Wait-Ui {@(Menus-Ui).Count -eq 2}) 'live-compression-submenu'
 [UiNative]::Capture($h,"$out/app-compress-submenu.png");Key-Ui 36;Key-Ui 13
 Check-Ui (Wait-Ui {@(Get-ChildItem -LiteralPath $fixture -Filter '*.zip').Count -eq 1}) 'live-compression-creates-zip' $chosen.Id
 $zip=Get-ChildItem -LiteralPath $fixture -Filter '*.zip'|Select-Object -First 1
 $archive=[IO.Compression.ZipFile]::OpenRead($zip.FullName)
 try{Check-Ui (@($archive.Entries|Where-Object {$_.FullName -eq 'Note.txt'}).Count -eq 1) 'zip-contains-selected-file'}finally{$archive.Dispose()}
}finally{
 $checks|Export-Csv -LiteralPath "$out/app-checks.csv" -NoTypeInformation -Encoding utf8
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill();$run.WaitForExit()}
 # Only this script's unique fixture is removed.
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
}
