param(
 [string]$Out=$env:RE_UI_OUT,
 [string]$DependencyDirectory=$env:RE_GEOMETRY_DEPS,
 [string]$Reference='C:\Users\PC\RustExplorer-References\parity-20261217\zoom\native-all',
 [switch]$Windowed
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
if(!$Out -or !$DependencyDirectory){throw 'Pass external -Out and isolated -DependencyDirectory (or RE_UI_OUT/RE_GEOMETRY_DEPS)'}
$repo=Split-Path $PSScriptRoot -Parent
$outPath=[IO.Path]::GetFullPath($Out)
if($outPath.StartsWith(($repo.TrimEnd('\')+'\'),[StringComparison]::OrdinalIgnoreCase)){throw 'Evidence must be external'}
[void][IO.Directory]::CreateDirectory("$outPath/frames")
if($Reference){
 $nativeRows=Import-Csv -LiteralPath "$Reference/measurements.csv"
 $nativeLines=[Collections.Generic.List[string]]::new()
 foreach($state in ($nativeRows|Group-Object State)){
  $row=$state.Group[0];$native=Get-Content -Raw -LiteralPath "$Reference/$($row.State)-geometry.json"|ConvertFrom-Json
  $nativeLines.Add((@('S',$row.State,$row.Mode,$row.Size,[int]$native.List.Width,[int]$native.List.Height)-join "`t"))
  foreach($item in $native.Items){
   if($item.Rect.Width -le 0 -or $item.Rect.Height -le 0){continue}
   $nativeLines.Add((@('I',$item.Name,([int]$item.Rect.X-[int]$native.List.X),([int]$item.Rect.Y-[int]$native.List.Y),[int]$item.Rect.Width,[int]$item.Rect.Height)-join "`t"))
  }
 }
 [IO.File]::WriteAllLines("$outPath/native-rectangles.tsv",$nativeLines,[Text.UTF8Encoding]::new($false))
}
$view=Join-Path $repo 'src/files/view.rs'
$geometry=Join-Path $repo 'src/files/geometry.rs'
$instrumentedView=[IO.File]::ReadAllText($view).Replace('self.measure(entries);','let geometry_started=Instant::now(); self.measure(entries); geometry_record(geometry_started.elapsed());')
[IO.File]::WriteAllText("$outPath/view.rs",($instrumentedView+[IO.File]::ReadAllText((Join-Path $PSScriptRoot 'geometry-probe.rs'))))
$instrument=@'

impl Metrics {
 pub(super) fn probe_counts(&self)->(u64,bool) { (self.shared.measured.load(Ordering::Acquire),self.shared.sleeping.load(Ordering::Acquire)) }
}
'@
[IO.File]::WriteAllText("$outPath/geometry.rs",([IO.File]::ReadAllText($geometry)+$instrument))
$baseline=@(& git -C $repo show 9143c2a:src/files/view.rs)
if($LASTEXITCODE -ne 0){throw 'Published .3 geometry baseline missing'}
$referenceProbe=@'

pub unsafe fn probe_reference(dc:HDC,body:RECT,entries:&[Entry],mode:i32,size:i32,scale:f32)->(Vec<RECT>,RECT,f64) {
 let mut page=Page::default();page.set_mode(mode,size);
 page.paint(dc,body,entries,scale,true,0,POINT{x:-1,y:-1},false);
 ((0..entries.len()).map(|i|page.item_rect(i).unwrap()).collect(),page.content,page.limit)
}
'@
[IO.File]::WriteAllText("$outPath/reference.rs",(($baseline -join "`n")+"`n"+$referenceProbe))
$probeHost=[IO.File]::ReadAllText((Join-Path $PSScriptRoot 'geometry-host.rs'))
$probeHost=$probeHost.Replace('__VIEW__',("$outPath/view.rs").Replace('\','/')).Replace('__REFERENCE__',("$outPath/reference.rs").Replace('\','/')).Replace('__MEDIA__',(Join-Path $repo 'src/files/media.rs').Replace('\','/')).Replace('__INPUT__',(Join-Path $repo 'src/files/input.rs').Replace('\','/')).Replace('__FOLDER__',(Join-Path $repo 'src/folder_view.rs').Replace('\','/')).Replace('__OPTIONS__',(Join-Path $repo 'src/options.rs').Replace('\','/')).Replace('__DIAGNOSTICS__',(Join-Path $repo 'src/diagnostics.rs').Replace('\','/'))
[IO.File]::WriteAllText("$outPath/host.rs",$probeHost)
$windows=Get-ChildItem -LiteralPath $DependencyDirectory -Filter 'libwindows-*.rlib'|Sort-Object LastWriteTime -Descending|Select-Object -First 1
if(!$windows){throw 'Build the isolated application before running this check'}
$rustc=Get-Command rustc -ErrorAction SilentlyContinue
if(!$rustc){$rustc=Get-Item "$env:USERPROFILE/.cargo/bin/rustc.exe"}
& $rustc --edition 2021 -C opt-level=3 "$outPath/host.rs" -L "dependency=$DependencyDirectory" --extern "windows=$($windows.FullName)" -o "$outPath/geometry-probe.exe"
if($LASTEXITCODE -ne 0){throw 'Geometry source probe compilation failed'}
[pscustomobject]@{Source=$view;ViewSHA256=(Get-FileHash -Algorithm SHA256 $view).Hash;GeometrySHA256=(Get-FileHash -Algorithm SHA256 $geometry).Hash;MediaSHA256=(Get-FileHash -Algorithm SHA256 (Join-Path $repo 'src/files/media.rs')).Hash;OptionsSHA256=(Get-FileHash -Algorithm SHA256 (Join-Path $repo 'src/options.rs')).Hash;DiagnosticsSHA256=(Get-FileHash -Algorithm SHA256 (Join-Path $repo 'src/diagnostics.rs')).Hash;Baseline='9143c2a';Reference=$Reference;Dependency=$windows.FullName;OS=[Environment]::OSVersion.VersionString;Windowed=[bool]$Windowed}|ConvertTo-Json|Set-Content "$outPath/run.json" -Encoding utf8
$probeArgs=@($outPath)
if($Windowed){$probeArgs+='windowed'}
& "$outPath/geometry-probe.exe" @probeArgs *> "$outPath/probe.log"
if($LASTEXITCODE -ne 0){Get-Content "$outPath/probe.log";throw 'Geometry regression failed; inspect checks.csv and timings.csv'}
$checks=@(Import-Csv "$outPath/checks.csv")
"PASS $($checks.Count) geometry checks; evidence: $outPath"
