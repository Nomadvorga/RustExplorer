# Folder Options integration

This work integrates the app-owned General / View / Search property sheet into RustExplorer. Both More > Options routes use it: custom filesystem/search tabs and the Shell-hosted namespace route. The original integration was based on v0.1.4.3 (`9143c2a`); the combined implementation preserves v0.1.4.7 asynchronous geometry and native left/right OLE transfers.

Nine preferences are enabled: startup location, hidden items, protected hidden items, registered filename extensions, compact density, item selection checkboxes, icons instead of thumbnails, full-path titles, and recursive search through system folders. The other seven persisted keys remain disabled because their host behavior is incomplete.

## Behavior and scope

Ordinary filesystem listings and all three filename-search paths consume immutable settings snapshots: the direct scanner, built-in scope index, and Everything IPC candidate filter. Hidden+system entries require both visibility switches. System-only entries and ordinary dot names remain visible. `SearchSystemFolders` controls recursion through system directories independently of item visibility; an explicitly chosen hidden/system search root is still searched. Reparse exclusions, access errors, bounded channels and cancellation remain in force.

The scope index includes the two visibility switches and system-folder descent in its cache identity. Warm-index and Everything candidates revalidate current item metadata and ancestor visibility. Extension labels are regenerated in the worker, including on warm queries. Apply cancels incompatible generations, disconnects their receivers and restarts affected active and inactive tabs. Selected items and the cursor are restored by full path across partial batches; deliberate selection input cancels pending restoration.

`Entry.name`, search `Hit.name`, and filesystem paths retain their original values. A separate worker-produced label drives rendering, measurement, type selection, UI Automation, preview captions and inline rename placement. Extension association resolution is cached per worker and honors registration, `NeverShowExt` and `AlwaysShowExt`. Directory names, unknown extensions, dotfiles and trailing dots keep their suffixes. No association registry lookup runs during paint, hit testing or UI Automation. Shell association-change notifications retire worker caches by refreshing affected models.

Inline rename derives the original editing name from the real filesystem path, independent of Explorer's extension preference. A hidden suffix is appended to the edited stem before the Shell file operation. Copy, move, delete, open, context menus and undo continue to receive real paths.

Filesystem breadcrumb children and sidebar descendants use the same visibility predicate. Apply prunes newly excluded sidebar branches immediately, then wakes its worker to rebuild the same expanded paths; stale snapshots with a different policy are rejected. Shell-supplied pinned rows are filtered too. Network/virtual-only children remain provider controlled.

Home and Gallery filter filesystem items returned by their Shell collection providers and compute app extension labels on their collection workers. Apply disconnects the previous collection generation and requests a new one while retaining the last snapshot for path/scroll restoration. These providers still decide which items belong to their collections; the app cannot reveal an item the provider does not return. Arbitrary virtual namespace views retain Windows' own visibility and filename presentation. The dialog identifies its filesystem/search scope. Full Home/Gallery and virtual-provider parity is not claimed.

## Details columns and physical filters

Physical folders use an app-owned Details header while virtual Shell spaces retain Windows' own view. The header supports the Name, Status, Date modified, Type, Size, Tags, Track number, Title, Artists, Album, Length, Date created, Authors and Categories properties. A header context menu can toggle columns, resize all columns to content, and open the column customization submenu for order, width and visibility changes. Profiles are stored independently from the existing per-folder view/zoom record; an exact folder profile overrides the inherited Documents, Downloads, Pictures, Music or Videos template.

The physical list provides dynamic Type values from `System.ItemTypeText`, size ranges including no data, empty, tiny, small, medium, large, huge and gigantic, local-date buckets for modified/created dates, and metadata filtering for Authors, Categories, Tags and Title. Shell property reads run asynchronously on a COM worker with a bounded process cache. Metadata can appear after the initial rows; a filter is reapplied when a property batch arrives. Downloads and descendants default to descending modified-date sorting with visible local date group headers; group expansion state and grouping by other properties are not persisted. Native Shell lists continue to own their native columns, filters and full grouping.

## Enabled / remaining matrix

| Key | Restore Defaults | Application status | Remaining work or scope |
| --- | --- | --- | --- |
| `Startup` | Home | **Enabled** | Launches without an argument and new tabs use Home, This PC or Downloads. Explicit launch targets and the current path passed to a new window take priority. |
| `NewWindow` | Reuse window | Disabled | Ordinary folder activation must respect it without overriding explicit tab/window commands. |
| `SingleClick` | Double-click | Disabled | Complete hover selection, dwell, cursor, release activation, double-click suppression and keyboard behavior. |
| `UnderlineHover` | Hover only | Disabled | Depends on complete single-click behavior and label rendering. |
| `ShowHidden` | Off | **Enabled** | Filesystem listings/search, filesystem sidebar/breadcrumb children; collection filtering is provider bounded. |
| `ShowProtected` | Off | **Enabled** | Independent hidden+system gate; native confirmation before enabling. Both visibility switches are required. |
| `HideExtensions` | On | **Enabled** | Worker labels, UIA, type selection, preview and safe rename for filesystem/search items. Virtual views remain Windows controlled. |
| `Compact` | Off | **Enabled** | Denser Details/List/Small icons in filesystem/search tabs. Item heights and row pitches at 96 DPI follow a paired native measurement; checkboxes, other DPI, interpolated icon sizes and navigation density have narrower scope. |
| `ItemCheckboxes` | Off | **Enabled** | Visible checkboxes in all custom filesystem/search modes, pointer/Space/Ctrl/Shift selection, captured cancellation and UIA checkbox children with Toggle. Home/Gallery selection controls and virtual views retain their existing behavior. |
| `IconsOnly` | Off | **Enabled** | Filesystem/search, Home and Gallery image workers/cache generations. Cached and late thumbnails are retired; new work requests only icons. The explicit Preview pane remains independent. |
| `FullPathTitle` | Off | **Enabled** | Physical folders use their full path except the localized roots of Documents, Downloads, Pictures, Music and Videos, which keep their Shell display names. Home, Gallery, This PC, search and other virtual locations also retain meaningful captions. Entering a known folder uses its full path. Apply, navigation, tab switching and completed Shell navigation refresh the title. |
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

Compact and checkbox Apply updates every existing filesystem/search page without restarting enumeration or changing selected paths. Density changes keep the first visible item anchored when the scroll range permits. At 96 DPI Compact uses the native measured item height/pitch: Details 22/21 px, List 20/21 px, and Small icons with sixteen-pixel icons 20/21 px. Details deliberately preserves the native one-pixel overlap between item bounds; rectangle selection includes both bounds at that shared edge. For other small-icon sizes the app uses `(icon size + 4)/(icon size + 5)` px, which remains an interpolation. Large icon grids, Tiles and Content retain their current density. With Compact off all existing layout formulas remain on their original branches. The custom navigation tree retains its current spacing; enabled native checkbox offsets, text/icon raster alignment and other DPI have not been matched by this measurement.

Each checkbox is a child of its path-based UIA list item and exposes `IToggleProvider`, current state, bounds, name and ToggleState property changes. Pointer checkboxes toggle on release, preserve the existing group, use Shift for an anchor range and Ctrl for additive toggling. Space toggles the focused item. Pressing a checkbox captures the pointer and freezes model/options application until release or cancellation; crossing the drag threshold cancels the toggle without transferring a file drag. File-body gestures retain the existing drag threshold and group-preserving behavior. Rename placement starts after the checkbox/icon gutter.

`files::view::Page::set_settings(Settings)` owns presentation policy and calls the media policy invalidator. Filesystem media requests and Gallery image requests carry generations, queued work/cache entries are invalidated on policy changes, and late results are rejected even after switching back. Home uses a cancelled collection receiver and an image-cache key including `IconsOnly`. Already executing Shell calls cannot be interrupted; their results are discarded and remaining work is cancelled. New Icons-only requests never enter the thumbnail extraction branch. Gallery also skips slow property enrichment while icons-only is selected, cancels retired collection workers between items, and rebuilds metadata after a policy switch so turning thumbnails back on restores enrichment. The app does not change Shell-hosted virtual namespace presentation or suppress images in the explicitly opened Preview pane.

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

The saved corpus contains the native Compact registry definition but no measured compact geometry. The bounded `tools/options-native-density-probe.ps1` launch used an owned `RustParity*` desktop, its own fixture and frame lookup, and read-only inherited settings. It did not write Explorer preferences. The first attempt failed to attach the hidden Explorer input queue before collecting measurements. After correcting the probe's zero-handle check, the second attempt measured inherited standard geometry: Small icons 308×30 px / 31 px pitch, List 140×32 px / 33 px pitch, Details 598×24 px / 28 px pitch. `UseCompactMode` was absent, so this run establishes no compact result. Evidence is under `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-followup\native-density-02` (`measurements.csv`, `run.json`, initial UIA tree and four captures). The failed attempt's log is retained alongside it. No main-desktop input was used.

A later paired native experiment is separate from the frozen corpus: `C:\Users\PC\RustExplorer-References\compact-20261217T042112\COMPACT-HANDOFF.md`. It applied the actual Compact checkbox through an owned Explorer window and verified it in a reopened Options dialog. At 96 DPI, Details changes from 598×24 px / 28 px pitch to 598×22 px / 21 px pitch; List changes from 126×32 / 33 to 126×20 / 21, with its 136 px column pitch unchanged; Small icons changes from 308×30 / 31 to 308×20 / 21, with its 309 px column pitch unchanged. The other five view-mode pairs retain their bounds and pitches. Widths are fixture/window dependent. This experiment also observed a denser native navigation tree, which the custom sidebar does not yet implement. Native item checkboxes stayed disabled, so their offsets remain unmeasured. All 81 capture hashes and 48 unchanged fixture files passed validation; the prior unchecked Compact state and exact absence of `UseCompactMode`, owned view state, cursor and foreground were restored before window closure.

## Original integration validation and reproduction

All application builds and checks use an external target directory; primary compiled sources and the release version are untouched:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$target = "$env:LOCALAPPDATA\Temp\opencode\rustexplorer-options-integration-target"
cargo test --offline --target-dir $target -- --test-threads=1
cargo build --offline --target-dir $target
```

The original `b38b341` application suite passed **63 tests, 0 failed, 5 ignored**, followed by a successful warning-free debug build. The test suite includes ordinary listings under all visibility/label combinations, all sixteen search policy combinations compared across scanner/index/Everything candidate filtering, stale-policy index reuse, original name/path retention, cancellation/backpressure, sidebar branch pruning/stale-snapshot rejection, and selection/cursor restoration across partial listing/search batches. A subsequent targeted pass repeated each search policy on its warm path and changed only labels while reusing the scope. Everything candidate checks do not require or claim a live Everything service integration pass. Existing ignored live-provider/benchmark tests remain explicitly separate.

Run the real application integration check on an owned hidden desktop:

```powershell
$env:RE_EXE = "$target\debug\RustExplorer.exe"
$env:RE_UI_OUT = "$env:LOCALAPPDATA\Temp\opencode\rustexplorer-options-integration-ui"
.\tools\ui-isolated.ps1 -Script .\tools\options-integration-check.ps1 -Log "$env:RE_UI_OUT.log"
```

The GUI script uses a unique OptionsTests record and owned filesystem fixture; it never changes global Explorer preferences. It checks both menu routes, unsupported controls, Apply/Cancel/reopen, hidden/protected confirmation, extension labels via UIA, active/inactive search/listing refresh, a second application process, path-based selection, rename suffix safety, preview capture, the native failed-save popup/draft/retry path, and deferred external settings changes during captured rectangle selection. It closes only its own processes and removes its fixture and settings key. Evidence includes `checks.csv`, `trace.txt`, applied listing/search captures, the dialog from a Shell namespace, preview, and save-error captures. The localized save-error button is resolved from its live native controls, without assuming an English caption or control ID.

Run the complete input/scroll/geometry regression set with an explicit isolated baseline (the runner now includes `options-view` as well):

```powershell
.\tools\options-regression-check.ps1
```

The runner invokes each suite on a separate owned hidden desktop and cleans its isolated baseline and fixture-specific view records. The original four-preference evidence is under `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-regressions`, with `summary.csv`, per-suite check CSVs, measurements and captures.

| Original `b38b341` GUI suite | Passed | Failed |
| --- | ---: | ---: |
| Options integration, including the added external-change gesture checks | 60 | 0 |
| Native file operations and view transitions | 65 | 0 |
| Rectangle selection and deferred filesystem updates | 26 | 0 |
| Immediate scrolling | 25 | 0 |
| Strict native zoom, geometry and persistence | 854 | 0 |
| **Total** | **1,030** | **0** |

The rectangle suite verifies that a filesystem update cannot change row indices while a gesture is captured and appears after release with selection preserved. The options suite additionally verifies that an external settings reload waits during capture, applies after release or Escape, and preserves selected paths. The immediate-scroll suite verifies movement before the wheel call returns, fractional detents, direction reversal, burst distance and clamping. Zoom checks use the read-only original-Explorer measurements and retain the strict geometry comparison: all 392 rows in `zoom-parity/comparison.csv` have zero width, height, column-pitch and row-pitch error; the run saved 47 screenshots. After adding the six gesture assertions, only the options-integration suite needed rerunning; the other four suites passed against the same application binary.

The standalone module checks remain available through `tools/options-check.ps1 -Ui`. The original integration passed thirteen logic/storage tests and one explicitly invoked native test containing five property-sheet scenarios: Cancel without write, Apply then Cancel, page Defaults, unsupported-control rejection, and keyboard radio groups. Its logs and page captures are under `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-check-final`.

### Original presentation follow-up evidence

The original follow-up on `b38b341`, before merging asynchronous geometry, passed **70 tests, 0 failed, 5 ignored** with a warning-free debug build. Its seven added tests cover Compact geometry/check bounds at 100/125/150/200% model scale, density anchoring, pointer/keyboard modifier/cancellation/drag behavior, filesystem media policy over all supported thumbnail formats and icon sizes, stale results across repeated policy changes, Home image identity/cancelled receivers, and Gallery cache/collection cancellation without losing the last snapshot. These scale checks validate arithmetic and containment; they are not native DPI or full-pixel comparisons.

The focused `tools/options-view-check.ps1` run passes **49 GUI assertions**. Its real app proof includes Cancel, Apply, Cancel after Apply, reopening, enabled/disabled preferences in newly launched processes, active search/inactive listing/other-process refresh, path-preserving selection, UIA Toggle state, mouse/Space/Ctrl/Shift behavior, drag-threshold/Escape/double-click cancellation, rename gutter and original filename, frozen options/listing updates during checkbox capture, rejected Toggle during capture, disabled stale providers, checkbox containment in all eight modes, and visible thumbnail replacement/restoration. The owned PNG had 8,640 matching colored pixels before Icons only, 0 while enabled, and 8,384 after disabling it. The enabled generation recorded no thumbnail extraction requests.

The original complete regression run, `regressions-final-serial`, passed all six suites against that same pre-merge binary:

| Follow-up GUI suite | Passed | Failed |
| --- | ---: | ---: |
| Options integration | 60 | 0 |
| Compact, item checkboxes and Icons only | 49 | 0 |
| Native file operations and view transitions | 65 | 0 |
| Rectangle selection and deferred filesystem updates | 26 | 0 |
| Immediate scrolling | 25 | 0 |
| Strict native zoom, geometry and persistence | 854 | 0 |
| **Total** | **1,079** | **0** |

All **392** rows in its `zoom-parity/comparison.csv` have zero width, height, column-pitch and row-pitch difference. Its `zoom-parity/frames` contains 47 mode/size captures and two List scroll captures. These are standard-density comparisons against the saved native corpus; they do not establish Compact parity or .7 integration behavior.

Reproduce that focused suite after building:

```powershell
$env:RE_EXE = "$target\debug\RustExplorer.exe"
$env:RE_UI_OUT = "$env:LOCALAPPDATA\Temp\opencode\rustexplorer-options-followup\view-options"
.\tools\ui-isolated.ps1 -Script .\tools\options-view-check.ps1 -Log "$env:RE_UI_OUT.log"
```

Evidence root: `C:\Users\PC\AppData\Local\Temp\opencode\rustexplorer-options-followup`. `application-tests-final.log`, `build-final.log`, `tested-sources.csv` and `validation-build.json` identify the final source/binary; `view-options-final` contains the 49 checks, measurements, trace and four screenshots. `regressions-final-serial/summary.csv` and each suite's `checks.csv` record the complete final regression result, with the repeated thumbnail proof in `regressions-final-serial/options-view`. `standalone-final` repeats all thirteen logic/storage tests and the explicitly invoked five-scenario native property-sheet test successfully against this final module. Home/Gallery worker policy and cancellation are implemented and unit tested; the PNG GUI extraction/pixel proof covers filesystem views, not live Home/Gallery collection items.

An intermediate full repeat in `regressions-final` stopped in native-files after eight passing assertions when UIA `FindAll` threw an unrecognized-error exception during a view transition. No failed native-files assertion was recorded before that traversal error. The interrupted run and its diagnostics are retained separately from the subsequent serial repeat.

High-contrast, screen-reader event delivery/fidelity, other Windows versions, live Everything service behavior, full Home/Gallery interaction, and arbitrary virtual namespaces remain outside the verified scope. Checkbox Toggle/state, bounds, stale references and capture rejection have the focused GUI coverage above; native DPI comparisons and broader screen-reader behavior are not claimed. The integration GUI run covers filesystem/search behavior; expanded sidebar refresh is covered by the unit test rather than a separate GUI traversal. Disabled keys must stay disabled until their host behavior and application checks are complete.

## Combined integration on v0.1.4.7

The release unit suite for the combined source passed **77 tests, 0 failed, 5 ignored**. This includes an additional real GDI worker test covering short display labels with long unchanged real names, streaming and settled measurement, icon wrapping, List width, and rejection of the previous policy ticket. The two existing probe-only dead-code warnings remain; there are no new compiler warnings.

The combined binary passed 65 Options GUI assertions (including five new scrollbar-capture and association-deferral assertions), 65 native-file assertions, 26 rectangle assertions, 25 instant-scroll assertions and 854 zoom/persistence assertions: **1,035 GUI assertions, 0 failed**. All 392 standard-density comparison rows still have zero width, height, column-pitch and row-pitch error. Standalone checks passed 13 logic/storage tests and the explicitly invoked native test with five property-sheet scenarios. Evidence is under `C:\Users\PC\RustExplorer-References\parity-20261217\options-base-{combined,capture,native}`. The initial 60-assertion Options run was extended and rerun; the other suites used the same binary.

The independent focused source proof passed **168 checks and 1,454 exact rectangle comparisons**: 1,326 published `.3` baseline rectangles across 26 states and 128 label-policy rectangles. It exercises both measurement sources, policy-ticket invalidation, held coordinates, anchors and original parsing identities. Its 100,000-entry in-memory cases stop with partial geometry and verify worker sleep. Maximum observed geometry scheduling/adoption was 0.0959 ms; these bounded DIB observations do not measure full settlement, physical frame latency or disk enumeration. Evidence and reproduction: `C:\Users\PC\RustExplorer-References\parity-20261217\options-geometry-labels\geometry-label-handoff.md` (`validation-03`).

The final v0.1.4.8 PE build repeated all **77 release tests**, then passed **65 Options and 65 native-file GUI assertions**. The final-build evidence is under `release-0.1.4.8-final-hidden` beside the other parity artifacts.

## Combined presentation validation

The presentation preferences are merged with the asynchronous Page and native left/right OLE implementation. The combined release suite passed **84 tests, 0 failed, 5 ignored**. This includes the seven presentation tests and the displayed-label GDI worker test. The two existing probe-only dead-code warnings remain; there are no new compiler warnings.

After adopting the paired native Compact measurements, the updated binary passed **52 presentation, 26 rectangle and 25 instant-scroll assertions**, including all three measured Compact row modes. Evidence: `C:\Users\PC\RustExplorer-References\parity-20261217\options-presentation-measured-compact`.

The final **v0.1.4.9** PE build passed **1,087 GUI assertions, zero failures**: 65 Options, 52 presentation, 65 native-file, 26 rectangle, 25 instant-scroll and 854 zoom/persistence checks. All 392 standard-density comparison rows retain zero geometry error. The final executable also passed **43 physical OLE checks** (26 right-button, 17 left-button), including exact Unicode shortcut targets, real copy/move bytes, cancellation and bidirectional Explorer transfers. Standalone checks repeated 13 logic/storage tests and the five-scenario native property-sheet test. Final evidence is under `release-0.1.4.9-{final-hidden,final-regression,physical,options-native}` beside the other parity artifacts. The native-file helper now waits for each installed Shell clipboard command to finish before changing keyboard focus; content and source-removal assertions remain strict.

The bounded source proof passed **1,783 checks and 6,508 exact rectangle comparisons**. This includes 574 saved native rectangles across sixteen standard/Compact states at actual 96 DPI, with zero coordinate error, while retaining the independent published `.3` standard baseline. Thirty held-option cases cover sixty transitions across input, scrollbar and external OLE freezes; old geometry tickets are rejected and nonzero anchors and selected real paths survive. All 334 observed requests obey scheduling/packet bounds. Its 100,000-entry in-memory cases stop while Icon/List geometry remains partial and verify sleeping workers. Maximum scheduling/adoption was 0.1100 ms; these measurements do not establish disk enumeration, full settlement or frame rate. Native checkbox offsets and 32px interpolation remain unmeasured. Evidence and reproduction: `C:\Users\PC\RustExplorer-References\parity-20261217\options-presentation-geometry\presentation-geometry-handoff.md` (`validation-02`).

## Integration notes

`Page::set_settings(Settings)` applies presentation policy to existing and newly created filesystem/search tabs. Compact and checkbox changes invalidate the existing asynchronous generation and preserve the viewport anchor. `Page::paint` retains its immutable `Arc<Vec<Entry>>` source, sparse metrics, bounded streaming packets and cancellable worker. Both name sources measure `Entry.label`; operations retain original names and paths.

Both left- and right-button release handlers pass the release point to `Input::finish_at`. Checkbox presses remain captured until release/cancel, reject release outside the checkbox, and do not start a file transfer. File-body gestures retain the initiating button, deferred group selection and native OLE source. Model/search mutation, Options, association changes and UIA mutations use the captured-input/scrollbar/external-OLE freeze guards; release, cancellation and unfreeze post deferred work.

`Media::set_icons_only` adds policy generations around the existing requested-size bitmap/icon extraction, alpha conversion, cloud-cache restrictions and bounded queues. The thumbnail threshold remains above sixteen logical pixels at the current scale. Policy changes retire cached, queued and late images. Home cache identity includes policy and its collection receiver is cancelled; Gallery requests/completions carry a policy generation. These workers retain their existing collection scope and path restoration.

Options snapshots on new tabs, modal Options outside App borrows, immediate filesystem scrolling and independent per-location mode/zoom persistence remain in place.
