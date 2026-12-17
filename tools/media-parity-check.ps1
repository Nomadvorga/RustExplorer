param(
 [string]$Out=$env:RE_UI_OUT,
 [string]$DependencyDirectory=$env:RE_MEDIA_DEPS,
 [string]$Reference,
 [switch]$StrictReference=$true,
 [string]$Video,
 [int[]]$Sizes=@(16,17,18,32,33,48,49,96,97,128,256)
)
$ErrorActionPreference='Stop'
if(!$Out){throw 'Set RE_UI_OUT or pass -Out to an external evidence directory'}
if(!$DependencyDirectory){throw 'Pass -DependencyDirectory for the isolated build debug/deps directory (or set RE_MEDIA_DEPS)'}
$repo=Split-Path $PSScriptRoot -Parent
$source=Join-Path $repo 'src/files/media.rs'
$outPath=[IO.Path]::GetFullPath($Out)
if($outPath.StartsWith(($repo.TrimEnd('\')+'\'),[StringComparison]::OrdinalIgnoreCase)){throw 'Evidence must stay outside the source worktree'}
[void][IO.Directory]::CreateDirectory("$outPath/frames")
$fixture=Join-Path $outPath ('Media-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory("$fixture/A-Folder")
Add-Type -AssemblyName System.Drawing
foreach($spec in @(@('B-Square.png',512,512,'png'),@('C-Landscape.jpg',512,256,'jpg'),@('D-Portrait.png',128,256,'png'),@('E-Small.png',24,12,'png'))){
 $bitmap=[Drawing.Bitmap]::new([int]$spec[1],[int]$spec[2]);$g=[Drawing.Graphics]::FromImage($bitmap)
 try{$g.Clear([Drawing.Color]::FromArgb(255,239,17,181));$bitmap.Save((Join-Path $fixture $spec[0]),$(if($spec[3] -eq 'jpg'){[Drawing.Imaging.ImageFormat]::Jpeg}else{[Drawing.Imaging.ImageFormat]::Png}))}finally{$g.Dispose();$bitmap.Dispose()}
}
if($Video){Copy-Item -LiteralPath $Video -Destination "$fixture/F-Video.mp4"}
[IO.File]::WriteAllText("$fixture/G-Text.txt",'Owned media fixture')
Copy-Item -LiteralPath "$env:WINDIR/System32/cmd.exe" -Destination "$fixture/H-Executable.exe"
[IO.File]::WriteAllText("$fixture/I-Broken.png",'Not a valid PNG: fallback must remain visible')
$transparent=[Drawing.Bitmap]::new(32,32,[Drawing.Imaging.PixelFormat]::Format32bppArgb)
try{
 foreach($x in 8..23){foreach($y in 8..23){$transparent.SetPixel($x,$y,[Drawing.Color]::FromArgb(128,255,0,0))}}
 $transparent.Save("$fixture/J-Alpha.png",[Drawing.Imaging.ImageFormat]::Png)
}finally{$transparent.Dispose()}
$probe=@'

pub unsafe fn parity_probe(root:&std::path::Path,out:&std::path::Path,sizes:&[i32]) {
 use std::{fs,io::Write,os::windows::fs::MetadataExt};
 use windows::Win32::Foundation::*;
 CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().unwrap();
 let mut checks=fs::File::create(out.join("checks.csv")).unwrap();
 writeln!(checks,"Check,Passed,Detail").unwrap();
 macro_rules! check {($ok:expr,$name:expr,$detail:expr)=>{{let ok=$ok;writeln!(checks,"{},{},{}",$name,ok,$detail).unwrap();checks.flush().unwrap();assert!(ok,"{}: {}",$name,$detail);}}}
 let names=["A-Folder","B-Square.png","C-Landscape.jpg","D-Portrait.png","E-Small.png","F-Video.mp4","G-Text.txt","H-Executable.exe","I-Broken.png","J-Alpha.png"];
 let entries:Vec<_>=names.into_iter().filter_map(|name|{let path=root.join(name);let m=fs::metadata(&path).ok()?;Some(Entry{path,name:name.into(),is_dir:m.is_dir(),attributes:m.file_attributes(),size:m.len(),modified:m.last_write_time()})}).collect();
 let mut metadata=fs::File::create(out.join("extraction.csv")).unwrap();
 writeln!(metadata,"Size,Name,Thumbnail,Width,Height,InvalidPremultipliedPixels,HasBitmap,HasIcon").unwrap();
 let mut media=Media::default();
 let visible:Vec<_>=(0..entries.len()).map(|i|(i,RECT::default())).collect();
 for &size in sizes {
  media.set_view(if size<=32{2}else{1},1.);
  let start=Instant::now();
  loop {
   media.prepare(&entries,&visible,size);
   if entries.iter().all(|e|media.cache.contains_key(&Media::request(e,size,1.).key)){break;}
   assert!(start.elapsed()<Duration::from_secs(30),"media worker timeout at {size}");
   std::thread::sleep(Duration::from_millis(10));
  }
  let side=280;let width=side*entries.len() as i32;let height=side*2;
  let info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{biSize:size_of::<BITMAPINFOHEADER>() as u32,biWidth:width,biHeight:-height,biPlanes:1,biBitCount:32,biCompression:BI_RGB.0,..Default::default()},..Default::default()};
  let mut bits=std::ptr::null_mut();let canvas=Bitmap(CreateDIBSection(None,&info,DIB_RGB_COLORS,&mut bits,None,0).unwrap());
  let pixels=std::slice::from_raw_parts_mut(bits.cast::<u8>(),(width*height*4) as usize);
  for (i,pixel) in pixels.chunks_exact_mut(4).enumerate(){let bg=if (i/width as usize)<side as usize{0x19}else{0xf4};pixel.copy_from_slice(&[bg,bg,bg,255]);}
  let dc=CreateCompatibleDC(None);let old=SelectObject(dc,canvas.0.into());let source=CreateCompatibleDC(None);
  for (index,entry) in entries.iter().enumerate(){
   let image=&media.cache[&Media::request(entry,size,1.).key].image;
   let (mut w,mut h,mut invalid)=(0,0,0);
   if let Some(bitmap)=&image.bitmap{
    let mut object=BITMAP::default();GetObjectW(bitmap.0.into(),size_of::<BITMAP>() as i32,Some((&mut object as *mut BITMAP).cast()));w=object.bmWidth;h=object.bmHeight.abs();
    let bytes=bitmap_pixels(bitmap.0,w,h);
    invalid=bytes.chunks_exact(4).filter(|p|p[0]>p[3]||p[1]>p[3]||p[2]>p[3]).count();
   }
   let icon=!image.icon.0.is_invalid();
   writeln!(metadata,"{size},{},{},{w},{h},{invalid},{},{}",entry.name,image.thumbnail,image.bitmap.is_some(),icon).unwrap();
   check!(image.bitmap.is_some()||icon,format!("source-{size}-{}",entry.name),"visible extracted result");
   check!(invalid==0,format!("alpha-{size}-{}",entry.name),format!("invalid={invalid}"));
   if ["A-Folder","G-Text.txt","H-Executable.exe"].contains(&entry.name.as_str()) && size>=48 {
    check!(w>=size&&h>=size,format!("resolution-{size}-{}",entry.name),format!("{w}x{h}"));
   }
   if entry.name=="B-Square.png" && size>16 {
    check!(image.thumbnail,format!("thumbnail-{size}"),"decoded PNG");
    check!(w>=size&&h>=size,format!("thumbnail-resolution-{size}"),format!("{w}x{h}"));
   }
   if entry.name=="I-Broken.png" {check!(!image.thumbnail,format!("broken-fallback-{size}"),"icon fallback");}
   for row in 0..2{
    let rect=RECT{left:index as i32*side+8,top:row*side+8,right:index as i32*side+8+size,bottom:row*side+8+size};
    check!(media.draw(dc,source,entry,size,rect),format!("draw-{size}-{row}-{}",entry.name),"GDI composite");
   }
  }
  let _=windows::Win32::Graphics::Gdi::GdiFlush();
  if size==96 {
   let index=entries.iter().position(|e|e.name=="J-Alpha.png").unwrap();
   for row in 0..2{
    let rect=RECT{left:index as i32*side+8,top:row*side+8,right:index as i32*side+8+size,bottom:row*side+8+size};
    let bounds=image_bounds(rect,size,32,32,true,1,1.);
    let offset=(((bounds.top+16)*width+bounds.left+16)*4) as usize;let p=&pixels[offset..offset+4];
    let (red,other)=if row==0{(140i32,12i32)}else{(250,122)};
    check!((i32::from(p[2])-red).abs()<=2&&(i32::from(p[1])-other).abs()<=2&&(i32::from(p[0])-other).abs()<=2,format!("transparent-composite-{row}"),format!("R={} G={} B={}",p[2],p[1],p[0]));
   }
  }
  let mut data=Vec::new();let total=54+pixels.len() as u32;data.extend_from_slice(b"BM");data.extend_from_slice(&total.to_le_bytes());data.extend_from_slice(&[0;4]);data.extend_from_slice(&54u32.to_le_bytes());data.extend_from_slice(std::slice::from_raw_parts((&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),40));data.extend_from_slice(pixels);
  fs::write(out.join("frames").join(format!("{size}.bmp")),data).unwrap();
  SelectObject(dc,old);DeleteDC(source);DeleteDC(dc);
  let jobs=media.shared.jobs.lock().unwrap();check!(jobs.pending.len()<=80&&jobs.active.len()<=9,format!("queue-bound-{size}"),format!("pending={} active={}",jobs.pending.len(),jobs.active.len()));drop(jobs);
  check!(media.cache.len()<=256&&media.cache.values().map(|c|c.bytes).sum::<usize>()<=16*1024*1024,format!("cache-bound-{size}"),format!("entries={}",media.cache.len()));
 }
 // Keep100k names outside the timed interval; prepare must only visit the10 visible names.
 let large:Vec<_>=(0..100_000).map(|i|if i<entries.len(){entries[i].clone()}else{let mut entry=entries[1].clone();entry.path=root.join(format!("unrequested-{i:06}.png"));entry}).collect();
 let start=Instant::now();media.prepare(&large,&visible,96);let elapsed=start.elapsed();
 check!(elapsed<Duration::from_millis(50),"visible-only-100k-prepare",format!("microseconds={}",elapsed.as_micros()));
 check!(!media.cache.keys().any(|k|k.contains("unrequested-")),"no-offscreen-extraction","100000 total entries");
 let before=cpu_100ns();std::thread::sleep(Duration::from_millis(500));let cpu=cpu_100ns().saturating_sub(before);
 check!(cpu<500_000,"idle-worker-cpu",format!("milliseconds={:.3}",cpu as f64/10_000.));
 let jobs=media.shared.jobs.lock().unwrap();check!(jobs.pending.is_empty()&&jobs.active.is_empty(),"idle-worker-queue","no work left");drop(jobs);
 metadata.flush().unwrap();drop(media);CoUninitialize();
}
unsafe fn bitmap_pixels(bitmap:HBITMAP,width:i32,height:i32)->Vec<u8>{
 let mut pixels=vec![0;(width*height*4) as usize];let dc=CreateCompatibleDC(None);let mut info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{biSize:size_of::<BITMAPINFOHEADER>() as u32,biWidth:width,biHeight:-height,biPlanes:1,biBitCount:32,biCompression:BI_RGB.0,..Default::default()},..Default::default()};
 assert_eq!(GetDIBits(dc,bitmap,0,height as u32,Some(pixels.as_mut_ptr().cast()),&mut info,DIB_RGB_COLORS),height);DeleteDC(dc);pixels
}
fn cpu_100ns()->u64{unsafe{
 #[link(name="kernel32")]extern "system"{fn GetCurrentProcess()->isize;fn GetProcessTimes(process:isize,creation:*mut u64,exit:*mut u64,kernel:*mut u64,user:*mut u64)->i32;}
 let(mut c,mut e,mut k,mut u)=(0,0,0,0);assert_ne!(GetProcessTimes(GetCurrentProcess(),&mut c,&mut e,&mut k,&mut u),0);k+u
}}
'@
[IO.File]::WriteAllText("$outPath/media-probe-source.rs",([IO.File]::ReadAllText($source)+$probe))
$rustModule=("$outPath/media-probe-source.rs").Replace('\','/')
$main=@'
#![allow(dead_code,unused_must_use)]
use windows::Win32::{Graphics::Gdi::*,UI::WindowsAndMessaging::*};
mod preview{use super::*;pub struct Bitmap(pub HBITMAP);unsafe impl Send for Bitmap{}impl Drop for Bitmap{fn drop(&mut self){unsafe{let _=DeleteObject(self.0.into());}}}}
mod sidebar{use super::*;pub struct Icon(pub HICON);unsafe impl Send for Icon{}impl Drop for Icon{fn drop(&mut self){unsafe{let _=DestroyIcon(self.0);}}}}
const WM_APP_FILES_MEDIA:u32=0x8000+101;
mod files{
 pub mod model{#[derive(Clone)]pub struct Entry{pub path:std::path::PathBuf,pub name:String,pub is_dir:bool,pub attributes:u32,pub size:u64,pub modified:u64}}
 #[path="__SOURCE__"]pub mod media;
}
fn main(){let args:Vec<_>=std::env::args().collect();let sizes:Vec<_>=args[3].split(',').map(|v|v.parse().unwrap()).collect();unsafe{files::media::parity_probe(std::path::Path::new(&args[1]),std::path::Path::new(&args[2]),&sizes)}}
'@
[IO.File]::WriteAllText("$outPath/media-probe.rs",$main.Replace('__SOURCE__',$rustModule))
$windows=Get-ChildItem -LiteralPath $DependencyDirectory -Filter 'libwindows-*.rlib'|Sort-Object LastWriteTime -Descending|Select-Object -First 1
if(!$windows){throw "Missing compiled windows dependency in $DependencyDirectory; build the isolated binary first"}
$rustc=Get-Command rustc -ErrorAction SilentlyContinue
if(!$rustc){$rustc=Get-Item "$env:USERPROFILE/.cargo/bin/rustc.exe"}
& $rustc --edition 2021 -C opt-level=2 "$outPath/media-probe.rs" -L "dependency=$DependencyDirectory" --extern "windows=$($windows.FullName)" -o "$outPath/media-probe.exe"
if($LASTEXITCODE -ne 0){throw 'Source probe compilation failed'}
[pscustomobject]@{Fixture=$fixture;Source=$source;SourceSHA256=(Get-FileHash -Algorithm SHA256 $source).Hash;Dependency=$windows.FullName;Sizes=$Sizes;Video=$Video;Reference=$Reference;OS=[Environment]::OSVersion.VersionString}|ConvertTo-Json -Depth 4|Set-Content "$outPath/run.json" -Encoding utf8
& "$outPath/media-probe.exe" $fixture $outPath ($Sizes -join ',') *> "$outPath/probe.log"
if($LASTEXITCODE -ne 0){Get-Content "$outPath/probe.log";throw 'Media source probe failed; see checks.csv'}
foreach($bmp in Get-ChildItem -LiteralPath "$outPath/frames" -Filter '*.bmp'){
 $image=[Drawing.Bitmap]::new($bmp.FullName)
 try{$image.Save([IO.Path]::ChangeExtension($bmp.FullName,'png'),[Drawing.Imaging.ImageFormat]::Png)}finally{$image.Dispose()}
}
# Reference footprints are measured from Explorer screenshots, never inferred
# from our placement code. Keep nonmatching types/sizes in the CSV as evidence.
if($Reference){
 $native=Import-Csv -LiteralPath "$Reference/footprints.csv"
 $names=@('A-Folder','B-Square.png','C-Landscape.jpg','D-Portrait.png','E-Small.png')
 if($Video){$names+='F-Video.mp4'}
 $names+=@('G-Text.txt','H-Executable.exe','I-Broken.png','J-Alpha.png')
 $comparison=foreach($size in $Sizes){
  $frame="$outPath/frames/$size.png";$image=[Drawing.Bitmap]::new($frame)
  try{
   foreach($n in $native|Where-Object {[int]$_.Size -eq $size}){
    $index=[Array]::IndexOf($names,$n.Name);if($index -lt 0){continue}
    $minX=$size;$minY=$size;$maxX=-1;$maxY=-1;$count=0
    for($y=0;$y -lt $size;$y++){for($x=0;$x -lt $size;$x++){
     $pixel=$image.GetPixel($index*280+8+$x,8+$y)
     $match=if($n.Name -match '^[B-E]-'){$pixel.R -gt 200 -and $pixel.B -gt 120 -and $pixel.G -lt 100}else{[Math]::Max([Math]::Abs($pixel.R-25),[Math]::Max([Math]::Abs($pixel.G-25),[Math]::Abs($pixel.B-25))) -gt 24}
     if($match){$minX=[Math]::Min($minX,$x);$minY=[Math]::Min($minY,$y);$maxX=[Math]::Max($maxX,$x);$maxY=[Math]::Max($maxY,$y);$count++}
    }}
    if($maxX -lt 0){$minX=0;$minY=0;$width=0;$height=0}else{$width=$maxX-$minX+1;$height=$maxY-$minY+1}
    # Native49 has separately recorded sizing differences for the JPEG
    # and tiny PNG. Video filmstrip decoration is outside this extraction fix.
    $eligible=($size -ge 33 -and $n.Name -ne 'F-Video.mp4' -and !($size -eq 49 -and $n.Name -in @('C-Landscape.jpg','E-Small.png')))
    $dx=$minX-[int]$n.X;$dy=$minY-[int]$n.Y;$dw=$width-[int]$n.Width;$dh=$height-[int]$n.Height
    $maximumDifference=(@($dx,$dy,$dw,$dh)|ForEach-Object{[Math]::Abs($_)}|Measure-Object -Maximum).Maximum
    [pscustomobject]@{Size=$size;Name=$n.Name;NativeX=$n.X;NativeY=$n.Y;NativeWidth=$n.Width;NativeHeight=$n.Height;X=$minX;Y=$minY;Width=$width;Height=$height;XDifference=$dx;YDifference=$dy;WidthDifference=$dw;HeightDifference=$dh;Pixels=$count;GeometryChecked=$eligible;MaximumError=$maximumDifference}
   }
  }finally{$image.Dispose()}
 }
 $comparison|Export-Csv "$outPath/comparison.csv" -NoTypeInformation -Encoding utf8
 $checks=@(Import-Csv "$outPath/checks.csv")
 $checks+=@($comparison|Where-Object {$_.GeometryChecked}|ForEach-Object{[pscustomobject]@{Check="native-footprint-$($_.Size)-$($_.Name)";Passed=($_.MaximumError -le 1);Detail="maximum coordinate/size error=$($_.MaximumError)"}})
 $checks|Export-Csv "$outPath/checks.csv" -NoTypeInformation -Encoding utf8
 if($StrictReference -and @($checks|Where-Object {[string]$_.Passed -ieq 'false'}).Count){throw 'Native footprint regression; inspect comparison.csv'}
}
$checks=Import-Csv "$outPath/checks.csv"
"PASS $($checks.Count) media source checks; evidence: $outPath"
