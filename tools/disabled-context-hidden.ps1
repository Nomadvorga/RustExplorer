$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Path "$PSScriptRoot/ui-native.cs" -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus,System.Runtime.InteropServices,System.Collections,System.Linq
$desktop=[UiNative]::Desktop()
if($desktop -notmatch '^RustParity'){throw 'An owned hidden test desktop is required'}
"Desktop: $desktop" | Set-Content -LiteralPath "$env:RE_UI_OUT/desktop.txt"
$unit=Start-Process -FilePath $env:RE_TEST_EXE -ArgumentList '--test-threads=1','--nocapture' -Wait -PassThru -RedirectStandardOutput "$env:RE_UI_OUT/unit-tests.log" -RedirectStandardError "$env:RE_UI_OUT/unit-tests-errors.log"
if($unit.ExitCode -ne 0){Get-Content "$env:RE_UI_OUT/unit-tests.log" -Tail 90;Get-Content "$env:RE_UI_OUT/unit-tests-errors.log" -Tail 70;throw "Unit tests failed ($($unit.ExitCode))"}
Get-Content "$env:RE_UI_OUT/unit-tests.log" -Tail 5
foreach($suite in 'popup','context'){
 $result=Start-Process -FilePath $env:RE_TEST_EXE -ArgumentList "$($suite)::tests::",'--ignored','--test-threads=1','--nocapture' -Wait -PassThru -RedirectStandardOutput "$env:RE_UI_OUT/$suite-tests.log" -RedirectStandardError "$env:RE_UI_OUT/$suite-tests-errors.log"
 if($result.ExitCode -ne 0){Get-Content "$env:RE_UI_OUT/$suite-tests.log" -Tail 70;Get-Content "$env:RE_UI_OUT/$suite-tests-errors.log" -Tail 60;throw "$suite tests failed"}
 Get-Content "$env:RE_UI_OUT/$suite-tests.log" -Tail 8
}
foreach($theme in 'light','dark'){
 $bitmap=[Drawing.Bitmap]::FromFile("$env:RE_UI_OUT/disabled-$theme.bmp")
 try{$bitmap.Save("$env:RE_UI_OUT/disabled-$theme.png",[Drawing.Imaging.ImageFormat]::Png)}finally{$bitmap.Dispose()}
}
