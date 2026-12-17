$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing,UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
if(!$env:RE_EXE -or !$env:RE_BASELINE_EXE -or !$env:RE_UI_OUT){throw 'RE_EXE, RE_BASELINE_EXE and RE_UI_OUT are required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Listing-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
$counts=if($env:RE_BENCH_FILES){@($env:RE_BENCH_FILES.Split(',')|ForEach-Object {[int]$_})}else{@(1000,10000,100000)}
$repeats=if($env:RE_BENCH_REPEATS){[int]$env:RE_BENCH_REPEATS}else{3}
$rows=[Collections.Generic.List[object]]::new()
$h=[intptr]::Zero;$owned=$null
$condition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::ListItem)
$walker=[System.Windows.Automation.TreeWalker]::ControlViewWalker
try {
 foreach($count in $counts){
  if($count -lt 2 -or $count -gt 100000){throw 'Fixture count must be between 2 and 100000'}
  $folder=Join-Path $fixture ('Files-'+$count)
  [void][IO.Directory]::CreateDirectory($folder)
  for($i=0;$i -lt $count;$i++){[IO.File]::WriteAllText((Join-Path $folder ('File{0:000000}.txt' -f $i)),'Owned listing benchmark')}
  foreach($repeat in 1..$repeats){
   foreach($variant in @('shell','native')){
     $exe=if($variant -eq 'shell'){$env:RE_BASELINE_EXE}else{$env:RE_EXE}
     $env:RE_DIAGNOSTICS=Join-Path $out "$variant-$count-$repeat.trace.txt"
    $watch=[Diagnostics.Stopwatch]::StartNew();$windowMs=$null;$firstMs=$null;$twoMs=$null
    $owned=Start-Process -FilePath $exe -ArgumentList ('"'+$folder+'"') -PassThru
    for($attempt=0;$attempt -lt 600;$attempt++){
     if($owned.HasExited){throw "Benchmark process exited: $variant"}
     if($h -eq [intptr]::Zero){$h=[UiNative]::Frame('RustExplorerFrame',$null,$owned.Id);if($h -ne [intptr]::Zero){$windowMs=$watch.Elapsed.TotalMilliseconds;[void][UiNative]::MoveWindow($h,0,0,1200,800,$true)}}
     if($h -ne [intptr]::Zero){
      try {
       $frame=[System.Windows.Automation.AutomationElement]::FromHandle($h)
       $first=$frame.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
       if($first -and $first.Current.Name -like 'File*' -and !$first.Current.IsOffscreen){
        if($null -eq $firstMs){$firstMs=$watch.Elapsed.TotalMilliseconds}
        $second=$walker.GetNextSibling($first)
        if($second -and $second.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $second.Current.Name -like 'File*' -and !$second.Current.IsOffscreen){$twoMs=$watch.Elapsed.TotalMilliseconds;break}
       }
      }catch [System.Windows.Automation.ElementNotAvailableException]{}
     }
     Start-Sleep -Milliseconds 15
    }
    if($null -eq $twoMs){throw "Two real visible rows did not appear for $variant/$count"}
    $owned.Refresh();$cpu=$owned.TotalProcessorTime.TotalMilliseconds
     Start-Sleep -Milliseconds 1500
     $complete=$null
     if($variant -eq 'native'){
      for($completion=0;$completion -lt 100;$completion++){
       if(Test-Path -LiteralPath $env:RE_DIAGNOSTICS){$complete=Get-Content -LiteralPath $env:RE_DIAGNOSTICS|Where-Object {$_ -like "*Files: complete $count entries in*"}|Select-Object -Last 1}
       if($complete){break};Start-Sleep -Milliseconds 100
      }
      if(!$complete){throw "Full native enumeration did not finish: $count"}
     }
    $owned.Refresh()
     $row=[pscustomobject]@{Variant=$variant;Files=$count;Repeat=$repeat;WindowMilliseconds=$windowMs;FirstRowMilliseconds=$firstMs;TwoRowsMilliseconds=$twoMs;CpuToRowsMilliseconds=$cpu;PrivateMiB=$owned.PrivateMemorySize64/1MB;WorkingMiB=$owned.WorkingSet64/1MB;CompleteTrace=$complete;Executable=$exe;Sha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash}
    $rows.Add($row);$row|ConvertTo-Json -Compress
    [UiNative]::Capture($h,"$out/$variant-$count-$repeat.png",$false)
    [void][UiNative]::PostMessage($h,16,0,0)
    if(!$owned.WaitForExit(3000)){$owned.Kill()}
    $h=[intptr]::Zero;$owned=$null
   }
  }
 }
}finally{
 if($owned){if($h -ne [intptr]::Zero){[void][UiNative]::PostMessage($h,16,0,0)};if(!$owned.WaitForExit(3000)){$owned.Kill()}}
 $rows|Export-Csv "$out/results.csv" -NoTypeInformation -Encoding utf8
 if(Test-Path -LiteralPath $fixture){Remove-Item -LiteralPath $fixture -Recurse -Force}
 $key=Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
 if($key){foreach($name in $key.GetValueNames()){$bytes=$key.GetValue($name);if($bytes -is [byte[]] -and $bytes.Length -ge 24 -and [Text.Encoding]::Unicode.GetString($bytes,24,$bytes.Length-24).StartsWith($fixture.ToLowerInvariant())){Remove-ItemProperty $key.PSPath -Name $name}}}
}
