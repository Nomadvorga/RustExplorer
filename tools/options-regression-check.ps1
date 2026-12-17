param(
    [string]$Out = 'C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-regressions'
)
$ErrorActionPreference = 'Stop'
if (!$env:RE_EXE) { throw 'RE_EXE must point to the isolated worktree build' }
[void][IO.Directory]::CreateDirectory($Out)
$Out = [IO.Path]::GetFullPath($Out)
$previousId = $env:RE_OPTIONS_TEST_ID
$previousOut = $env:RE_UI_OUT
$id = 'regressions-' + [guid]::NewGuid().ToString('N')
$settingsPath = 'Software\RustExplorer\OptionsTests\' + $id
$summary = [Collections.Generic.List[object]]::new()
try {
    # Explicit baseline keeps geometry/input assertions independent of the user's
    # Windows preferences. No production Options or Explorer values are written.
    [byte[]]$bytes = [Text.Encoding]::ASCII.GetBytes('REOPT001') + [BitConverter]::GetBytes([uint64]65535) + [byte[]]@(0,0,0,1,0,0,0,0,0,0,0,1,0,1,0,1)
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($settingsPath)
    try { $key.SetValue('State', $bytes, [Microsoft.Win32.RegistryValueKind]::Binary) } finally { $key.Dispose() }
    $env:RE_OPTIONS_TEST_ID = $id
    foreach ($name in 'options-integration', 'options-view', 'native-files', 'file-input', 'instant-scroll', 'zoom-parity') {
        $env:RE_UI_OUT = Join-Path $Out $name
        $script = Join-Path $PSScriptRoot ($name + '-check.ps1')
        & "$PSHOME\pwsh.exe" -NoProfile -File (Join-Path $PSScriptRoot 'ui-isolated.ps1') -Script $script -Log "$env:RE_UI_OUT.log"
        if ($LASTEXITCODE -ne 0) { throw "GUI suite failed: $name" }
        $checks = @(Import-Csv -LiteralPath (Join-Path $env:RE_UI_OUT 'checks.csv'))
        if (!$checks.Count -or @($checks | Where-Object Passed -ne 'True').Count) { throw "Failed or missing checks: $name" }
        $summary.Add([pscustomobject]@{ Suite=$name; Passed=$checks.Count; Failed=0 })
    }
    $summary | Export-Csv -LiteralPath (Join-Path $Out 'summary.csv') -NoTypeInformation -Encoding utf8
    $summary | Format-Table
} finally {
    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($settingsPath, $false)
    $env:RE_OPTIONS_TEST_ID = $previousId
    $env:RE_UI_OUT = $previousOut
    # Old regression scripts may retain a per-folder view entry for their owned
    # fixture. Remove only entries whose stored path is inside this evidence root.
    $views = Get-Item 'HKCU:\Software\RustExplorer\FolderViews' -ErrorAction SilentlyContinue
    if ($views) {
        foreach ($name in $views.GetValueNames()) {
            $record = $views.GetValue($name)
            if ($record -is [byte[]] -and $record.Length -ge 24) {
                $path = [Text.Encoding]::Unicode.GetString($record, 24, $record.Length - 24)
                if ($path.StartsWith($Out.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
                    Remove-ItemProperty -LiteralPath $views.PSPath -Name $name
                }
            }
        }
    }
}
