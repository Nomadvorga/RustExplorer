param([string]$Root='C:\Users\PC\RustExplorer-References\scroll-20261216')
$ErrorActionPreference='Stop'
$culture=[Globalization.CultureInfo]::GetCultureInfo('ru-RU')
function Number($value){[double]::Parse([string]$value,$culture)}
function Median($values){$sorted=@($values|Sort-Object);if($sorted.Count%2){$sorted[[int][Math]::Floor($sorted.Count/2)]}else{($sorted[$sorted.Count/2-1]+$sorted[$sorted.Count/2])/2}}
$rows=foreach($name in 'before-1','before-2','before-3','after-1','after-2-retry','after-3'){
 $dir=Join-Path $Root $name
 $summary=@(Get-Content "$dir/summary.jsonl"|ForEach-Object {$_|ConvertFrom-Json})
 $samples=@(Import-Csv "$dir/samples.csv"|Where-Object Phase -eq scroll)
 $engines=@(Import-Csv "$dir/gpu.csv"|Where-Object Phase -eq scroll|Group-Object Name|ForEach-Object {
  $all=@($_.Group);$first=$all[0];$last=$all[-1];$dt=(Number $last.Timestamp)-(Number $first.Timestamp)
  if($dt -gt 0){[pscustomobject]@{Name=$_.Name;Percent=100*((Number $last.RunningTime)-(Number $first.RunningTime))/$dt}}
 })
 $memory=@(Import-Csv "$dir/gpu-memory.csv"|Where-Object Phase -eq scroll)
 $scroll=$summary|Where-Object Phase -eq scroll
 $distance=Get-Content "$dir/distance.json" -Raw|ConvertFrom-Json
 [pscustomobject]@{Run=$name;CpuPercent=$scroll.CpuPercentMachine;CpuMs=$scroll.CpuMilliseconds;ScrollPercent=$scroll.ScrollPercent;BurstPercent=$distance.ScrollPercent;PrivateMiB=Median @($samples|ForEach-Object {Number $_.PrivateMiB});WorkingMiB=Median @($samples|ForEach-Object {Number $_.WorkingMiB});MaxGdi=($samples|Measure-Object Gdi -Maximum).Maximum;GpuPercent=($engines|Measure-Object Percent -Maximum).Maximum;GpuCommittedMiB=($memory|ForEach-Object {Number $_.CommittedMiB}|Measure-Object -Maximum).Maximum;Sha256=$distance.Sha256}
}
$rows|Export-Csv "$Root/comparison.csv" -NoTypeInformation -Encoding utf8
$rows|Format-Table Run,CpuPercent,PrivateMiB,WorkingMiB,GpuPercent,GpuCommittedMiB,ScrollPercent,BurstPercent -AutoSize
foreach($variant in 'before','after'){
 $group=@($rows|Where-Object Run -like "$variant*")
 [pscustomobject]@{Variant=$variant;CpuPercent=Median $group.CpuPercent;PrivateMiB=Median $group.PrivateMiB;WorkingMiB=Median $group.WorkingMiB;GpuPercent=Median $group.GpuPercent;GpuCommittedMiB=Median $group.GpuCommittedMiB}
}
