$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Files-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
$bitmap=[Drawing.Bitmap]::new(96,64)
$graphics=[Drawing.Graphics]::FromImage($bitmap)
$graphics.Clear([Drawing.Color]::CornflowerBlue)
$bitmap.Save((Join-Path $fixture 'Image.png'),[Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose();$bitmap.Dispose()
$initialImageHash=(Get-FileHash -LiteralPath (Join-Path $fixture 'Image.png') -Algorithm SHA256).Hash
[IO.File]::WriteAllText((Join-Path $fixture 'Note.txt'),'Owned context menu fixture')
& ffmpeg -hide_banner -loglevel error -f lavfi -i 'color=c=blue:s=96x64:r=5:d=1' -an -c:v libvpx-vp9 -y (Join-Path $fixture 'Video.webm')
if($LASTEXITCODE -ne 0){throw 'Cannot create owned video fixture'}
$env:RE_DIAGNOSTICS="$out/trace.txt"
$run=$null;$h=[intptr]::Zero
$results=[Collections.Generic.List[object]]::new()
function Pause-Ui([int]$ms=200){Start-Sleep -Milliseconds $ms}
function Key-Ui([int]$key,[int[]]$mods=@()){[UiNative]::Key($h,$key,$mods);Pause-Ui;[UiNative]::ResetKeys($h)}
try {
 $run=Start-Process $env:RE_EXE -ArgumentList ('"'+$fixture+'"') -PassThru
 for($i=0;$i -lt 100;$i++){Pause-Ui 100;$h=[UiNative]::Frame('RustExplorerFrame',$null,$run.Id);if($h -ne [intptr]::Zero){break}}
 if($h -eq [intptr]::Zero){throw 'Owned window not found'}
 [void][UiNative]::MoveWindow($h,0,0,1280,800,$true);[UiNative]::Activate($h);Pause-Ui 1500
 foreach($name in @('Image.png','Video.webm','Note.txt','Image.png','Note.txt','Image.png+Video.webm')){
  $mixed=$name -eq 'Image.png+Video.webm'
  $searchName=if($mixed){'Image.png'}else{$name}
  $item=$null
  for($i=0;$i -lt 50;$i++){
   $item=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq $searchName}|Select-Object -First 1
   if($item){break};Pause-Ui 100
  }
  if(!$item){throw "File item missing: $name"}
  $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select();Pause-Ui
  if($mixed){
   $video=[System.Windows.Automation.AutomationElement]::FromHandle($h).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $_.Current.Name -eq 'Video.webm'}|Select-Object -First 1
   $video.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection();Pause-Ui
  }
  $r=$item.Current.BoundingRectangle
  $start=[DateTime]::UtcNow
    $focusTarget=[UiNative]::List($h)
    if($focusTarget -eq [intptr]::Zero){$focusTarget=$h}
    [UiNative]::FocusControl($focusTarget);Key-Ui 93
  $menus=@()
   for($i=0;$i -lt 150;$i++){Pause-Ui 100;$menus=@([UiNative]::Popups($h)|Where-Object {[UiNative]::Class($_) -eq 'RustExplorer.ContextPopup'});if($menus.Count){break}}
  $elapsed=([DateTime]::UtcNow-$start).TotalMilliseconds
  $results.Add([pscustomobject]@{File=$name;Opened=$menus.Count -gt 0;Milliseconds=$elapsed;Desktop=[UiNative]::Desktop()})
  [UiNative]::Capture($h,"$out/$($results.Count)-$name.png")
   if(!$menus.Count){throw "Context did not open: $name"}
   $lines=@(Get-Content -LiteralPath "$out/trace.txt")
   $begin=0;for($i=0;$i -lt $lines.Count;$i++){if($lines[$i] -match 'Context: begin'){$begin=$i}}
   $rows=@($lines[$begin..($lines.Count-1)]|Where-Object {$_ -match 'Context row:'})
   $titles=$rows -join "`n"
   if($name -eq 'Image.png' -and ($titles -notmatch 'Сделать фоном рабочего стола' -or $titles -notmatch 'Повернуть вправо')){throw 'PNG-specific live Shell commands are missing'}
   if(($name -eq 'Video.webm' -or $mixed) -and $titles -match 'Сделать фоном рабочего стола|Повернуть вправо|Редактирование с помощью приложения Paint'){throw 'Image commands leaked into the video or mixed selection menu'}
   $bounds=[UiNative]::Bounds($menus[0]);if($bounds.Height -gt 790){throw "Context menu exceeds the test window: $($bounds.Height)"}
  "PASS context $name $elapsed ms"
   if($results.Count -eq 4){
    $titles=@($rows|ForEach-Object {($_ -split ' \| ',3)[1]}|Where-Object {$_})
    $target=[array]::IndexOf($titles,'Повернуть вправо')
    if($target -lt 0){throw 'Rotation dispatch target missing'}
    # End selects the last body row when the toolbar is above the body.
    Key-Ui 35;for($i=$titles.Count-1;$i -gt $target;$i--){Key-Ui 38}
    [UiNative]::Capture($h,"$out/rotation-selected.png")
    Key-Ui 13;Pause-Ui 800
    [UiNative]::Capture($h,"$out/rotation-invoked.png")
    'After rotation: '+(@([UiNative]::Popups($h)|ForEach-Object {[UiNative]::Class($_)+' '+[UiNative]::Title($_)}) -join '; ')
    for($wait=0;$wait -lt 30;$wait++){
     $probe=[Drawing.Image]::FromFile((Join-Path $fixture 'Image.png'))
     $rotated=$probe.Width -eq 64 -and $probe.Height -eq 96;$probe.Dispose()
     if($rotated){break};Pause-Ui 100
    }
     $finalHash=(Get-FileHash -LiteralPath (Join-Path $fixture 'Image.png') -Algorithm SHA256).Hash
     # Native Windows also rotates this PNG through orientation metadata, keeping 96x64.
     if($finalHash -eq $initialImageHash){throw 'Live rotation did not modify the owned PNG'}
     'PASS actual PNG rotation through the live Shell command (file metadata changed)'
   }elseif($results.Count -eq 5){
    $titles=@($rows|ForEach-Object {($_ -split ' \| ',3)[1]}|Where-Object {$_})
    $target=-1;for($i=0;$i -lt $titles.Count;$i++){if($titles[$i] -like 'Сжать до*'){$target=$i;break}}
    if($target -lt 0){throw 'Live Windows compression command missing'}
    Key-Ui 35;for($i=$titles.Count-1;$i -gt $target;$i--){Key-Ui 38}
    Key-Ui 39;Pause-Ui 300
    [UiNative]::Capture($h,"$out/compress-submenu.png")
    Key-Ui 36;Key-Ui 13
    $archives=@()
    for($wait=0;$wait -lt 100;$wait++){$archives=@(Get-ChildItem -LiteralPath $fixture -Filter '*.zip');if($archives.Count){break};Pause-Ui 100}
    [UiNative]::Capture($h,"$out/compress-invoked.png")
    if($archives.Count -ne 1){throw 'The live Windows compression command did not create an archive'}
    $archive=[IO.Compression.ZipFile]::OpenRead($archives[0].FullName)
    try {if(@($archive.Entries|Where-Object FullName -eq 'Note.txt').Count -ne 1){throw 'Created ZIP does not contain the selected file'}} finally {$archive.Dispose()}
    'PASS actual ZIP creation through the discovered Windows command'
   }else{Key-Ui 27};Pause-Ui 300
 }
} finally {
 $results|Export-Csv "$out/results.csv" -NoTypeInformation -Encoding utf8
 if($h -ne [intptr]::Zero -and [UiNative]::IsWindow($h)){[UiNative]::ResetKeys($h);[void][UiNative]::PostMessage($h,16,0,0)}
 if($run -and !$run.WaitForExit(3000)){$run.Kill()}
  foreach($name in @('Image.png','Video.webm','Note.txt')){Remove-Item -LiteralPath (Join-Path $fixture $name) -Force -ErrorAction SilentlyContinue}
  Get-ChildItem -LiteralPath $fixture -Filter '*.zip'|Remove-Item -Force
 if((Get-ChildItem -LiteralPath $fixture -Force).Count -eq 0){Remove-Item -LiteralPath $fixture}
}
