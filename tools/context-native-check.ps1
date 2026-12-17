$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
if([UiNative]::Desktop() -notmatch '^RustParity'){throw 'A hidden test desktop is required'}
$out=$env:RE_UI_OUT
[void][IO.Directory]::CreateDirectory($out)
$fixture=Join-Path $out ('Native-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
$shell=New-Object -ComObject Shell.Application
$results=[Collections.Generic.List[object]]::new()
try {
 foreach($extension in 'png','jpg'){
  $path=Join-Path $fixture "Image.$extension"
  $bitmap=[Drawing.Bitmap]::new(96,64);$graphics=[Drawing.Graphics]::FromImage($bitmap)
  $graphics.Clear([Drawing.Color]::CornflowerBlue);$graphics.FillRectangle([Drawing.Brushes]::Red,0,0,24,24)
  $format=if($extension -eq 'png'){[Drawing.Imaging.ImageFormat]::Png}else{[Drawing.Imaging.ImageFormat]::Jpeg}
  $bitmap.Save($path,$format);$graphics.Dispose();$bitmap.Dispose()
  $before=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
  $item=$shell.NameSpace($fixture).ParseName("Image.$extension")
  $verbs=@($item.Verbs()|ForEach-Object {$_})
  $verbs|ForEach-Object {$_.Name}|Set-Content "$out/native-$extension-verbs.txt" -Encoding utf8
  $rotate=$verbs|Where-Object {$_.Name.Replace('&','') -match '^Повернуть вправо|^Rotate right'}|Select-Object -First 1
  if(!$rotate){throw "Native Shell rotation is missing: $extension"}
  $rotate.DoIt()
  $changed=$false
  for($i=0;$i -lt 50;$i++){
   Start-Sleep -Milliseconds 100
   $image=[Drawing.Image]::FromFile($path)
   $width=$image.Width;$height=$image.Height;$orientation=if($image.PropertyIdList -contains 274){[BitConverter]::ToUInt16($image.GetPropertyItem(274).Value,0)}else{0}
   $image.Dispose()
   if($width -eq 64 -and $height -eq 96){$changed=$true;break}
  }
  $after=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
  $result=[pscustomobject]@{Extension=$extension;Method='FolderItemVerb.DoIt';RotatedDimensions=$changed;Width=$width;Height=$height;Orientation=$orientation;HashChanged=$before -ne $after}
  $results.Add($result);$result|ConvertTo-Json -Compress
 }
} finally {
 $results|Export-Csv "$out/native-results.csv" -NoTypeInformation -Encoding utf8
 foreach($extension in 'png','jpg'){Remove-Item -LiteralPath (Join-Path $fixture "Image.$extension") -ErrorAction SilentlyContinue}
 if((Get-ChildItem -LiteralPath $fixture -Force).Count -eq 0){Remove-Item -LiteralPath $fixture}
}
