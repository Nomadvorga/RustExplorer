param([string]$Root='C:\Users\PC\RustExplorer-References\native-20261217')
$ErrorActionPreference='Stop'
# The hidden test runners use the user's ru-RU numeric culture for CSV.
$culture=[Globalization.CultureInfo]::GetCultureInfo('ru-RU')
function Number($value){[double]::Parse([string]$value,$culture)}
function Median($values){
 $sorted=@($values|Sort-Object)
 if(!$sorted.Count){throw 'No measurements'}
 if($sorted.Count%2){$sorted[[int][Math]::Floor($sorted.Count/2)]}
 else{($sorted[$sorted.Count/2-1]+$sorted[$sorted.Count/2])/2}
}
$rows=foreach($variant in 'shell','native'){
 foreach($repeat in 1..3){
  $dir=Join-Path $Root "scroll-$variant-$repeat"
  $summary=@(Get-Content -LiteralPath "$dir/summary.jsonl"|ForEach-Object {$_|ConvertFrom-Json})
  $scroll=$summary|Where-Object Phase -eq scroll
  if(!$scroll -or $scroll.Wheels -ne 720){throw "Incomplete scroll measurement: $dir"}
  $samples=@(Import-Csv -LiteralPath "$dir/samples.csv"|Where-Object Phase -eq scroll)
  $engines=@(Import-Csv -LiteralPath "$dir/gpu.csv"|Where-Object Phase -eq scroll|Group-Object Name|ForEach-Object {
   $all=@($_.Group);$first=$all[0];$last=$all[-1]
   $dt=(Number $last.Timestamp)-(Number $first.Timestamp)
   if($dt -gt 0){100*((Number $last.RunningTime)-(Number $first.RunningTime))/$dt}
  })
  $memory=@(Import-Csv -LiteralPath "$dir/gpu-memory.csv"|Where-Object Phase -eq scroll)
  $distance=Get-Content -LiteralPath "$dir/distance.json" -Raw|ConvertFrom-Json
  [pscustomobject]@{
   Variant=$variant;Repeat=$repeat;CpuPercentMachine=$scroll.CpuPercentMachine
   CpuMilliseconds=$scroll.CpuMilliseconds;ScrollPercent=$scroll.ScrollPercent
   BurstScrollPercent=$distance.ScrollPercent
   PrivateMiB=Median @($samples|ForEach-Object {Number $_.PrivateMiB})
   WorkingMiB=Median @($samples|ForEach-Object {Number $_.WorkingMiB})
   MaxGdi=($samples|Measure-Object Gdi -Maximum).Maximum
   MaxHandles=($samples|Measure-Object Handles -Maximum).Maximum
   MaxEnginePercent=($engines|Measure-Object -Maximum).Maximum
   GpuCommittedMiB=($memory|ForEach-Object {Number $_.CommittedMiB}|Measure-Object -Maximum).Maximum
   Sha256=$distance.Sha256
  }
 }
}
$rows|Export-Csv -LiteralPath "$Root/scroll-comparison.csv" -NoTypeInformation -Encoding utf8
$medians=foreach($variant in 'shell','native'){
 $group=@($rows|Where-Object Variant -eq $variant)
 [pscustomobject]@{
  Variant=$variant;CpuPercentMachine=Median $group.CpuPercentMachine
  CpuMilliseconds=Median $group.CpuMilliseconds;PrivateMiB=Median $group.PrivateMiB
  WorkingMiB=Median $group.WorkingMiB;ScrollPercent=Median $group.ScrollPercent
  BurstScrollPercent=Median $group.BurstScrollPercent
  MaxEnginePercent=Median $group.MaxEnginePercent;GpuCommittedMiB=Median $group.GpuCommittedMiB
 }
}
$medians|ConvertTo-Json|Set-Content -LiteralPath "$Root/scroll-medians.json" -Encoding utf8
$rows|Format-Table Variant,Repeat,CpuPercentMachine,PrivateMiB,WorkingMiB,MaxEnginePercent,GpuCommittedMiB -AutoSize
$medians|ConvertTo-Json
