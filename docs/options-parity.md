# Folder Options integration

This work integrates the app-owned General / View / Search property sheet into RustExplorer. Both More > Options routes use it: custom filesystem/search tabs and the Shell-hosted namespace route. The original integration was based on v0.1.4.3 (`9143c2a`); the combined implementation preserves v0.1.4.7 asynchronous geometry and native left/right OLE transfers.

Four preferences are enabled: hidden items, protected hidden items, registered filename extensions, and recursive search through system folders. The other twelve persisted keys remain disabled because their host behavior is incomplete. A module helper or saved value alone does not enable a feature.

## Behavior and scope

Ordinary filesystem listings and all three filename-search paths consume immutable settings snapshots: the direct scanner, built-in scope index, and Everything IPC candidate filter. Hidden+system entries require both visibility switches. System-only entries and ordinary dot names remain visible. `SearchSystemFolders` controls recursion through system directories independently of item visibility; an explicitly chosen hidden/system search root is still searched. Reparse exclusions, access errors, bounded channels and cancellation remain in force.

The scope index includes the two visibility switches and system-folder descent in its cache identity. Warm-index and Everything candidates revalidate current item metadata and ancestor visibility. Extension labels are regenerated in the worker, including on warm queries. Apply cancels incompatible generations, disconnects their receivers and restarts affected active and inactive tabs. Selected items and the cursor are restored by full path across partial batches; deliberate selection input cancels pending restoration.

`Entry.name`, search `Hit.name`, and filesystem paths retain their original values. A separate worker-produced label drives rendering, measurement, type selection, UI Automation, preview captions and inline rename placement. Extension association resolution is cached per worker and honors registration, `NeverShowExt` and `AlwaysShowExt`. Directory names, unknown extensions, dotfiles and trailing dots keep their suffixes. No association registry lookup runs during paint, hit testing or UI Automation. Shell association-change notifications retire worker caches by refreshing affected models.

Inline rename derives the original editing name from the real filesystem path, independent of Explorer's extension preference. A hidden suffix is appended to the edited stem before the Shell file operation. Copy, move, delete, open, context menus and undo continue to receive real paths.

Filesystem breadcrumb children and sidebar descendants use the same visibility predicate. Apply prunes newly excluded sidebar branches immediately, then wakes its worker to rebuild the same expanded paths; stale snapshots with a different policy are rejected. Shell-supplied pinned rows are filtered too. Network/virtual-only children remain provider controlled.

Home and Gallery filter filesystem items returned by their Shell collection providers and compute app extension labels on their collection workers. Apply disconnects the previous collection generation and requests a new one while retaining the last snapshot for path/scroll restoration. These providers still decide which items belong to their collections; the app cannot reveal an item the provider does not return. Arbitrary virtual namespace views retain Windows' own visibility and filename presentation. The dialog identifies its filesystem/search scope. Full Home/Gallery and virtual-provider parity is not claimed.

## Enabled / remaining matrix

| Key | Restore Defaults | Application status | Remaining work or scope |
| --- | --- | --- | --- |
| `Startup` | Home | Disabled | Honor in launches, new default tabs and new windows; explicit targets must win. |
| `NewWindow` | Reuse window | Disabled | Ordinary folder activation must respect it without overriding explicit tab/window commands. |
| `SingleClick` | Double-click | Disabled | Complete hover selection, dwell, cursor, release activation, double-click suppression and keyboard behavior. |
| `UnderlineHover` | Hover only | Disabled | Depends on complete single-click behavior and label rendering. |
| `ShowHidden` | Off | **Enabled** | Filesystem listings/search, filesystem sidebar/breadcrumb children; collection filtering is provider bounded. |
| `ShowProtected` | Off | **Enabled** | Independent hidden+system gate; native confirmation before enabling. Both visibility switches are required. |
| `HideExtensions` | On | **Enabled** | Worker labels, UIA, type selection, preview and safe rename for filesystem/search items. Virtual views remain Windows controlled. |
| `Compact` | Off | Disabled | Measure native compact geometry and integrate layout, hit/rename/UIA bounds, scroll anchoring and DPI. Existing zoom geometry is untouched. |
| `ItemCheckboxes` | Off | Disabled | Complete custom layout, selection/drag input, painting and UIA Toggle semantics. The existing Shell-only menu is not this app preference. |
| `IconsOnly` | Off | Disabled | Cancel/invalidate thumbnail work and map supported providers. |
| `FullPathTitle` | Off | Disabled | Update native title on navigation/Apply with sensible namespace labels. |
| `StatusBar` | On | Disabled | Integrate viewport/chrome layout, painting and accessibility. |
| `ColorFiles` | Off | Disabled | Render NTFS attribute colors with selection/high-contrast precedence. |
| `InfoTips` | On | Disabled | Gate item tooltip creation, pending results and dismissal across supported views. |
| `TypeAheadSearch` | Select item | Disabled | Route typing to selection/search with IME, shortcuts and edit focus handled. Current type selection uses the displayed label. |
| `SearchSystemFolders` | On | **Enabled** | Scanner recursion, policy-aware scope index, Everything ancestor checks, active/inactive search restart. This is filename search, not Windows Search/AQS/content search. |

Other original actions remain unavailable: privacy/history clearing, Apply to Folders / Reset Folders, navigation/cloud options, restore-at-logon, separate process, sharing wizard, merge-conflict policy, empty-drive/drive-letter options, thumbnail overlays, arbitrary preview handlers, folder-size tooltips, archive traversal and file-content search. Unsupported tree commands and storage edits are capability gated, including synthetic input. Per-item help explains unavailable settings.

## Persistence and application coordination

Production storage is only `HKCU\Software\RustExplorer\Options\State`: strict 32-byte `REG_BINARY`, magic `REOPT001`, a 64-bit override mask, and sixteen validated values. Missing overrides inherit readable Windows preferences; Restore Defaults uses explicit app defaults for supported keys on the current page. No Explorer preferences or Shell bags are written.

Apply reloads and merges only keys actually edited and supported by the host, preserving unrelated edits from another window. A zero-wait `Local\RustExplorer.Options` mutex serializes the merge/write without blocking the UI. Corrupt, invalid or newer records are preserved and reported. A single registry value write makes each saved snapshot indivisible.

Apply invokes the host callback only after persistence. Cancel/close/Escape discard edits since the last successful Apply; OK applies then closes. Failed saves retain the dirty draft and leave the property sheet open. Restore Defaults does not save until Apply/OK. Unsupported controls cannot become overrides.

`src/preferences.rs` owns the shared immutable snapshot, modal reentry guard, registered cross-process change message, activation reload, and association observer. The dialog always opens outside the `App`/`RefCell` borrow. Other app windows reload their own store after the notification. `RE_OPTIONS_TEST_ID` selects only a validated child of `HKCU\Software\RustExplorer\OptionsTests\`; production uses the normal store.

Options and association changes are deferred during a captured filesystem pointer gesture, scrollbar capture, and the complete modal OLE transfer. Queue draining uses the same guards; READY posts on release/cancel/unfreeze apply the pending change afterward. Existing per-location mode/zoom storage (`FolderViews`, `REVIEW01`) is separate from these options and is never reset by the dialog. Immediate scrolling and the measured default 96-DPI geometry are preserved.

Both the streaming name packet and settled immutable-model paths in `files/geometry.rs` measure `Entry.label`. A settings/association refresh invalidates the Page generation, cancelling old measurements and cached tickets. The asynchronous worker, bounded requests, viewport priority, scroll anchoring and provisional geometry remain in place; changing label policy never restores a synchronous whole-folder text scan.

## Original evidence

Reference root: `C:\Users\PC\RustExplorer-References\parity-20261217` (read-only for this work).

| Evidence | Observation and limits |
| --- | --- |
| `settings/original-settings.json` | Windows 26H2 build 26340.10147. These are observed user preferences, not factory defaults. |
| `settings/windows-option-definitions.{json,csv}` | 44 registry definitions including groups and metadata; not every definition is present in the active dialog. This build uses `ShowEncryptCompressedColor`. |
| `settings/native-dialog-resources.json` | Active Russian General resource 29959: 251×226 dialog units. View 29960 and Search 29961: 240×230. All use 8pt MS Shell Dlg. |
| `capture/options-native-{0,1,2}.png` and control CSVs | Corpus-owner captures of labels, IDs, bounds and enabled/check states. |
| `capture/options-native-tree-1.csv` | 33 advanced rows including groups. `StateImage=0` is not evidence that the original checkbox is unchecked. |

The RustyFiles reference snapshot (`8cf5c754`) was read-only. No reference builds, runs or mutations were performed. Matching the reference's hidden/system semantics is not a substitute for an additional original-Explorer fixture experiment.

## Original integration validation and reproduction

All application builds and checks use an external target directory; primary compiled sources and the release version are untouched:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$target = "$env:LOCALAPPDATA\Temp\opencode\rustexplorer-options-integration-target"
cargo test --offline --target-dir $target -- --test-threads=1
cargo build --offline --target-dir $target
```

The application suite passed **63 tests, 0 failed, 5 ignored**, followed by a successful warning-free debug build. The test suite includes ordinary listings under all visibility/label combinations, all sixteen search policy combinations compared across scanner/index/Everything candidate filtering, stale-policy index reuse, original name/path retention, cancellation/backpressure, sidebar branch pruning/stale-snapshot rejection, and selection/cursor restoration across partial listing/search batches. A subsequent targeted pass repeated each search policy on its warm path and changed only labels while reusing the scope. Everything candidate checks do not require or claim a live Everything service integration pass. Existing ignored live-provider/benchmark tests remain explicitly separate.

Run the real application integration check on an owned hidden desktop:

```powershell
$env:RE_EXE = "$target\debug\RustExplorer.exe"
$env:RE_UI_OUT = "$env:LOCALAPPDATA\Temp\opencode\rustexplorer-options-integration-ui"
.\tools\ui-isolated.ps1 -Script .\tools\options-integration-check.ps1 -Log "$env:RE_UI_OUT.log"
```

The GUI script uses a unique OptionsTests record and owned filesystem fixture; it never changes global Explorer preferences. It checks both menu routes, unsupported controls, Apply/Cancel/reopen, hidden/protected confirmation, extension labels via UIA, active/inactive search/listing refresh, a second application process, path-based selection, rename suffix safety, preview capture, the native failed-save popup/draft/retry path, and deferred external settings changes during captured rectangle selection. It closes only its own processes and removes its fixture and settings key. Evidence includes `checks.csv`, `trace.txt`, applied listing/search captures, the dialog from a Shell namespace, preview, and save-error captures. The localized save-error button is resolved from its live native controls, without assuming an English caption or control ID.

Run the complete input/scroll/geometry regression set with an explicit isolated baseline:

```powershell
.\tools\options-regression-check.ps1
```

The runner invokes each suite on a separate owned hidden desktop and cleans its isolated baseline and fixture-specific view records. Regression evidence is under `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-regressions`, with `summary.csv`, per-suite check CSVs, measurements and captures.

| Final GUI suite | Passed | Failed |
| --- | ---: | ---: |
| Options integration, including the added external-change gesture checks | 60 | 0 |
| Native file operations and view transitions | 65 | 0 |
| Rectangle selection and deferred filesystem updates | 26 | 0 |
| Immediate scrolling | 25 | 0 |
| Strict native zoom, geometry and persistence | 854 | 0 |
| **Total** | **1,030** | **0** |

The rectangle suite verifies that a filesystem update cannot change row indices while a gesture is captured and appears after release with selection preserved. The options suite additionally verifies that an external settings reload waits during capture, applies after release or Escape, and preserves selected paths. The immediate-scroll suite verifies movement before the wheel call returns, fractional detents, direction reversal, burst distance and clamping. Zoom checks use the read-only original-Explorer measurements and retain the strict geometry comparison: all 392 rows in `zoom-parity/comparison.csv` have zero width, height, column-pitch and row-pitch error; the run saved 47 screenshots. After adding the six gesture assertions, only the options-integration suite needed rerunning; the other four suites passed against the same application binary.

The standalone module checks remain available through `tools/options-check.ps1 -Ui`. The final run passed thirteen logic/storage tests and one explicitly invoked native test containing five property-sheet scenarios: Cancel without write, Apply then Cancel, page Defaults, unsupported-control rejection, and keyboard radio groups. Its logs and page captures are under `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-check-final`.

DPI/high-contrast, screen-reader pattern fidelity, other Windows versions, live Everything service behavior, full Home/Gallery interaction, and arbitrary virtual namespaces remain outside the verified scope. The integration GUI run covers filesystem/search behavior; expanded sidebar refresh is covered by the unit test rather than a separate GUI traversal. Disabled keys must stay disabled until their host behavior and application checks are complete.

## Combined integration on v0.1.4.7

The release unit suite for the combined source passed **77 tests, 0 failed, 5 ignored**. This includes an additional real GDI worker test covering short display labels with long unchanged real names, streaming and settled measurement, icon wrapping, List width, and rejection of the previous policy ticket. The two existing probe-only dead-code warnings remain; there are no new compiler warnings.

The combined binary passed 65 Options GUI assertions (including five new scrollbar-capture and association-deferral assertions), 65 native-file assertions, 26 rectangle assertions, 25 instant-scroll assertions and 854 zoom/persistence assertions: **1,035 GUI assertions, 0 failed**. All 392 standard-density comparison rows still have zero width, height, column-pitch and row-pitch error. Standalone checks passed 13 logic/storage tests and the explicitly invoked native test with five property-sheet scenarios. Evidence is under `C:\Users\PC\RustExplorer-References\parity-20261217\options-base-{combined,capture,native}`. The initial 60-assertion Options run was extended and rerun; the other suites used the same binary.

The independent focused source proof passed **168 checks and 1,454 exact rectangle comparisons**: 1,326 published `.3` baseline rectangles across 26 states and 128 label-policy rectangles. It exercises both measurement sources, policy-ticket invalidation, held coordinates, anchors and original parsing identities. Its 100,000-entry in-memory cases stop with partial geometry and verify worker sleep. Maximum observed geometry scheduling/adoption was 0.0959 ms; these bounded DIB observations do not measure full settlement, physical frame latency or disk enumeration. Evidence and reproduction: `C:\Users\PC\RustExplorer-References\parity-20261217\options-geometry-labels\geometry-label-handoff.md` (`validation-03`).

The final v0.1.4.8 PE build repeated all **77 release tests**, then passed **65 Options and 65 native-file GUI assertions**. The final-build evidence is under `release-0.1.4.8-final-hidden` beside the other parity artifacts.

## Integration notes

The integration preserves asynchronous geometry and both left- and right-button OLE from v0.1.4.7. Application construction/message routing, filesystem input/pumping and sidebar visibility use the same preference snapshot.

New tabs receive the current options snapshot; modal Options opens outside App borrows. Pending options and queue draining share the pointer/scrollbar/OLE freeze, then restore selection by full path after READY posts on release/cancel. The change does not replace or reset the mode/zoom persistence introduced in .2.
