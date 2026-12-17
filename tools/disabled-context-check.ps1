param(
 [string]$Output=(Join-Path $env:LOCALAPPDATA 'Temp/opencode/disabled-context-validation'),
 [string]$TargetDirectory=(Join-Path $env:LOCALAPPDATA 'Temp/opencode/disabled-context-current-target')
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
$Output=[IO.Path]::GetFullPath($Output)
if((Test-Path -LiteralPath $Output) -and @(Get-ChildItem -LiteralPath $Output -Force).Count){throw 'Use a fresh, empty output directory'}
[void][IO.Directory]::CreateDirectory($Output)
$TargetDirectory=[IO.Path]::GetFullPath($TargetDirectory)
$cargo=Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe'
$savedEnvironment=@{}
foreach($name in 'RE_UI_OUT','RE_TEST_EXE','RE_EXE','RE_OPTIONS_TEST_ID'){$savedEnvironment[$name]=[Environment]::GetEnvironmentVariable($name)}
$id='disabled-'+[guid]::NewGuid().ToString('N')
$settingsPath='Software\RustExplorer\OptionsTests\'+$id
Push-Location $root
try {
 # Check the integrated current source, including Options and asynchronous Page.
 # The explicit baseline changes only this run's isolated application settings.
 [byte[]]$state=[Text.Encoding]::ASCII.GetBytes('REOPT001')+[BitConverter]::GetBytes([uint64]65535)+[byte[]]@(0,0,0,1,0,0,0,0,0,0,0,1,0,1,0,1)
 $key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($settingsPath)
 try{$key.SetValue('State',$state,[Microsoft.Win32.RegistryValueKind]::Binary)}finally{$key.Dispose()}
 $env:RE_OPTIONS_TEST_ID=$id
 $env:RE_UI_OUT=$Output
 & $cargo fmt --all -- --check
 if($LASTEXITCODE -ne 0){throw 'Formatting check failed'}
 & $cargo test --locked --release --target-dir $TargetDirectory --no-run --message-format=json > "$Output/test-build.jsonl" 2> "$Output/test-build.log"
 if($LASTEXITCODE -ne 0){Get-Content "$Output/test-build.jsonl"|ForEach-Object {$entry=$_|ConvertFrom-Json;if($entry.reason -eq 'compiler-message'){$entry.message.rendered}};throw 'Test build failed'}
 $artifacts=Get-Content "$Output/test-build.jsonl"|ForEach-Object {$_|ConvertFrom-Json}|Where-Object {$_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable}
 $env:RE_TEST_EXE=($artifacts|Select-Object -Last 1).executable
 if(!$env:RE_TEST_EXE){throw 'Test executable was not reported by Cargo'}
 & $cargo build --locked --release --target-dir $TargetDirectory --bin RustExplorer *> "$Output/app-build.log"
 if($LASTEXITCODE -ne 0){Get-Content "$Output/app-build.log" -Tail 60;throw 'App build failed'}
 $env:RE_EXE=Join-Path $TargetDirectory 'release/RustExplorer.exe'
 $sources=foreach($file in 'Cargo.toml','Cargo.lock','src/popup.rs','src/context.rs','src/labels/icons.rs','src/menus.rs','src/popup/tests.rs','src/context/tests.rs'){
  [pscustomobject]@{Path=$file;SHA256=(Get-FileHash -LiteralPath (Join-Path $root $file) -Algorithm SHA256).Hash}
 }
 [pscustomobject]@{SourceDirectory=$root;Executable=$env:RE_EXE;SHA256=(Get-FileHash -LiteralPath $env:RE_EXE -Algorithm SHA256).Hash;TestExecutable=$env:RE_TEST_EXE;TestSHA256=(Get-FileHash -LiteralPath $env:RE_TEST_EXE -Algorithm SHA256).Hash;Sources=@($sources)}|ConvertTo-Json -Depth 4|Set-Content -LiteralPath "$Output/build-identity.json" -Encoding utf8
 & "$PSScriptRoot/ui-isolated.ps1" -Script "$PSScriptRoot/disabled-context-hidden.ps1" -Log "$Output/hidden.log"
 if($LASTEXITCODE -ne 0){throw 'Hidden validation failed'}
 & "$PSScriptRoot/ui-isolated.ps1" -Script "$PSScriptRoot/disabled-context-app.ps1" -Log "$Output/app-hidden.log"
 if($LASTEXITCODE -ne 0){throw 'Application context validation failed'}
} finally {
 [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($settingsPath,$false)
 foreach($name in $savedEnvironment.Keys){[Environment]::SetEnvironmentVariable($name,$savedEnvironment[$name])}
 $views=Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
 if($views){foreach($name in $views.GetValueNames()){
  $record=$views.GetValue($name)
  if($record -is [byte[]] -and $record.Length -ge 24){
   $path=[Text.Encoding]::Unicode.GetString($record,24,$record.Length-24)
   if($path.StartsWith($Output.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)){Remove-ItemProperty -LiteralPath $views.PSPath -Name $name}
  }
 }}
 Pop-Location
}
"Validation: $Output"
