param(
    [switch]$Ui,
    [string]$Out = 'C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-check'
)
$ErrorActionPreference = 'Stop'
$previousPath = $env:PATH
$rustTools = Join-Path $env:USERPROFILE '.cargo\bin'
if (!(Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $rustTools 'cargo.exe'))) {
    $env:PATH = "$rustTools;$env:PATH"
}
try {
$root = Split-Path -Parent $PSScriptRoot
$module = Join-Path $root 'src\options.rs'
if (!(Test-Path -LiteralPath $module)) { throw "Missing options module: $module" }
[void][IO.Directory]::CreateDirectory($Out)
$project = Join-Path $Out 'harness'
[void][IO.Directory]::CreateDirectory($project)
@'
[package]
name = "rustexplorer-options-check"
version = "0.0.0"
edition = "2021"
[lib]
path = "harness.rs"
[dependencies]
windows = { version = "=0.61.3", features = ["Win32_Foundation", "Win32_System_Registry", "Win32_System_LibraryLoader", "Win32_Graphics_Gdi", "Win32_UI_Controls", "Win32_UI_WindowsAndMessaging", "Win32_UI_Input_KeyboardAndMouse", "Win32_UI_HiDpi", "Win32_UI_Shell", "Win32_UI_Shell_Common"] }
'@ | Set-Content -LiteralPath (Join-Path $project 'Cargo.toml') -Encoding utf8
@"
#![allow(dead_code, unused_must_use)]
#[path = r#"$module"#]
pub mod options;
"@ | Set-Content -LiteralPath (Join-Path $project 'harness.rs') -Encoding utf8
Copy-Item -LiteralPath (Join-Path $root 'app.manifest') -Destination (Join-Path $project 'app.manifest') -Force
@'
fn main() {
    let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("app.manifest");
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    println!("cargo:rerun-if-changed=app.manifest");
}
'@ | Set-Content -LiteralPath (Join-Path $project 'build.rs') -Encoding utf8
$manifest = Join-Path $project 'Cargo.toml'
$target = Join-Path $Out 'target'
& cargo test --offline --manifest-path $manifest --target-dir $target -- --test-threads=1 2>&1 | Tee-Object -FilePath (Join-Path $Out 'logic.log')
if ($LASTEXITCODE -ne 0) { throw 'Options compile/logic checks failed' }
if ($Ui) {
    $escapedManifest = $manifest.Replace("'", "''")
    $escapedTarget = $target.Replace("'", "''")
    $escapedEvidence = (Join-Path $Out 'native').Replace("'", "''")
    $run = Join-Path $Out 'run-options-ui.ps1'
    @"
`$ErrorActionPreference = 'Stop'
`$env:RE_OPTIONS_EVIDENCE = '$escapedEvidence'
& cargo test --offline --manifest-path '$escapedManifest' --target-dir '$escapedTarget' -- native_property_sheet --ignored --test-threads=1 --nocapture
if (`$LASTEXITCODE -ne 0) { throw 'Options native UI checks failed' }
"@ | Set-Content -LiteralPath $run -Encoding utf8
    & (Join-Path $PSScriptRoot 'ui-isolated.ps1') -Script $run -Log (Join-Path $Out 'ui.log')
    Add-Type -AssemblyName System.Drawing
    foreach ($capture in (Get-ChildItem -LiteralPath (Join-Path $Out 'native') -Filter '*.bmp')) {
        $image = [Drawing.Image]::FromFile($capture.FullName)
        try { $image.Save([IO.Path]::ChangeExtension($capture.FullName, '.png'), [Drawing.Imaging.ImageFormat]::Png) }
        finally { $image.Dispose() }
    }
}
"Options evidence: $Out"
} finally { $env:PATH = $previousPath }
