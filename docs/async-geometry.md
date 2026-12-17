# Asynchronous filename geometry

`Page::paint` no longer measures every filename. A lazy worker owns its memory DC, an independent copy of the exact painting font, a reusable UTF-16 buffer, and the same native `DrawTextW` flags as the measured .2/.3 layout. Paint only schedules work and adopts an immutable result. Wheel, zoom, paint and rectangle lookup do not rebuild directory-wide row offsets.

## Geometry policy

An unmeasured Icon name provisionally occupies one line. A row provisionally uses the largest known line count in that row, or one line if none is known. Unmeasured List extent uses the initial 88 logical pixels for its name column; the worker replaces that with the largest exact width it has found. These extents are estimates until `Page::geometry_status().2` is true. The status tuple is `(measured_names, total_names, final_geometry, measurement_failed)`.

Visible rows and explicit destinations (End, `ensure_visible`, or percent scroll) precede the sequential background scan. The same immutable snapshot supplies item heights, row positions, hit rectangles, rectangle intersections and scroll extent. A segment tree stores measured names and a second tree stores row maxima; missing subtrees represent provisional uniform rows. Prefix height, inverse row lookup, item height and row maximum queries take O(log n) work. The UI adopts the two roots without copying their contents. Regrouping after a column change happens on the worker.

When a batch changes heights above the viewport, the first visible item retains its position relative to the viewport. List uses the corresponding column anchor on its horizontal axis. An explicit keyboard destination is revealed again once its destination row is measured. Selection and cursor are not rewritten by measurement results. The existing State code continues to preserve selection by path when model updates or sorting change indices.

An offscreen `item_rect` is provisional until its metrics are known. Asking for an arbitrary exact distant rectangle before measuring preceding rows cannot be both immediate and exact. `ensure_visible` prioritizes that destination; the settled layout uses the original font, widths, wrapping limits, item heights and gaps. This change preserves immediate wheel movement and does not introduce a scrolling animation.

## Cancellation, ownership and bounds

The metric key includes immutable entries identity, model generation, the complete logical font descriptor, DPI, scale and effective physical label width. List uses a separate single-line format. Adjacent Icon sizes that share a label width (48/50/54/58 at 96 DPI) reuse the exact measurements. Columns affect row grouping rather than the text cache.

There is one pending request, one replaceable result, and at most three priority ranges of 2048 indices each. The worker checks cancellation between names and processes slices limited to 64 operations or 8ms; a single GDI call cannot be interrupted. Results publish at approximately 32ms intervals and at completion. The worker checks the ticket before publishing, and the UI only accepts its current ticket. Font/DPI/width/model changes issue new tickets. Navigation drops the old Page or invalidates its generation.

Up to three previous metric formats are retained. A conservative 48MiB estimate also evicts previous roots; the current format can exceed that estimate in very large folders. Active exact indexes necessarily occupy O(n) memory. The worker retains result leases until the UI releases them so that destroying a large obsolete tree takes place on the worker. Pending requests hold a weak source reference which only the worker upgrades. Dropping a Page requests cancellation without joining its thread on the UI, and the worker drains the ready slot before exit.

During enumeration/search, holding an extra strong reference to the growing model would make `Arc::make_mut` clone every Entry on the next append. `set_model_loading(true)` instead sends owned name packets limited to 256 names and 256KiB, using only the priority ranges. It does not hold a strong reference to the model. These streaming snapshots remain provisional, and the worker sleeps after that packet. Once loading ends, a full immutable snapshot permits the complete background scan.

The worker uses a condition variable, with no timer, polling interval or busy loop. `pause()` suspends measurement for a hidden/minimized Page; the next paint resumes it. Unsupported or failed GDI measurement sets the failure bit and leaves the geometry provisional instead of reporting completion. The worker runs below normal priority to reduce contention with interactive GDI painting.

## Required integration hooks

Immediately before `files.page.paint` in `App::paint_files`:

```rust
files.page.set_layout_frozen(files.input.active());
files.page.set_model_loading(files.model.loading);
```

While frozen, paint can schedule new work but cannot adopt or clear its geometry snapshot. The worker coalesces results into one ready slot. Existing release/cancel invalidation causes the next paint to adopt the latest result. Scrollbar drags also defer commits internally until `Page::release`. Keep State's existing model/search READY deferral throughout pointer gestures.

OLE source dragging pumps messages after `Input::active()` becomes false. Call `App::files_freeze_layout(true)` before releasing capture and `App::files_freeze_layout(false)` immediately after `drag_drop::begin` returns on success, cancellation or error. The helper applies the external geometry lease to all file Pages and wakes deferred model updates on release. `files_pump` also checks `Page::model_updates_frozen()` to defer model/search mutation throughout OLE and scrollbar capture. Normal scrollbar release posts model READY to drain deferred updates. These hooks are integrated in .7 while preserving the initiating button and native source-format handling from .6.

The minimized-window handler calls `files_pause()` so a hidden window stops geometry work. Both switching tabs and opening a new tab pause the previous Page. `WM_SETTINGCHANGE` and `WM_FONTCHANGE` invalidate the Page fonts; DPI changes are detected on paint. These invalidations cancel measurement but retain a gesture's geometry lease until release. Keep the media context call `self.media.set_view(self.mode, self.scale)` before media preparation.

## Validation

Use an isolated target directory:

```powershell
$env:CARGO_TARGET_DIR = 'C:\Users\PC\AppData\Local\Temp\opencode\geometry-target'
cargo build --bin RustExplorer
cargo test --bin RustExplorer files::view -- --test-threads=1
.\tools\geometry-check.ps1 `
  -Out 'C:\Users\PC\RustExplorer-References\parity-20261217\geometry\final' `
  -DependencyDirectory "$env:CARGO_TARGET_DIR\debug\deps" `
  -Reference 'C:\Users\PC\RustExplorer-References\parity-20261217\zoom\native-all'
```

The checker compiles the current actual view, worker, media and folder-view sources. Its owner wrappers and GDI fill/font helpers match the application's implementations. It uses real bitmap-backed GDI painting, including visible long ASCII/Cyrillic/Japanese filenames, and a 100k immutable in-memory model. Entry construction and logging are outside each timed paint. The baseline synchronous implementation is limited to a 51-name fixture; all original rectangles and extents are compared at 96 and 144 DPI. The previously captured native 47-state data is compared independently at 96 DPI. The tool records every native difference and does not infer native geometry from the new layout.

`checks.csv` covers cancellation, real Input rectangle selection, selected paths, release/OLE/invalidation viewport anchoring, distant destination priority, hidden/idle sleeping, width cache reuse, full 100k settlement and every row prefix. `timings.csv` separates cold/wheel/settling paints, UI geometry scheduling and total background settlement. The checker instruments the scheduling call only to time it; its behavior is unchanged. Whole-paint guards reject 250ms stalls and the geometry-scheduling guard rejects 8ms stalls. These regression thresholds are not a frame-rate or latency guarantee. Across validation runs GDI whole-paint outliers reached 175ms under concurrent load; moving directory-wide measurement off-thread does not make visible text rendering free.

`-Windowed` additionally creates an owned native window on a hidden `RustParity...` desktop and runs the real Page through WM_PAINT, wheel/zoom and key messages while another thread checks dispatch latency. It refuses the main desktop. Run it through the existing `ui-isolated.ps1`; the checker does not send global keys, create 100k physical files or modify Explorer preferences. Source hashes, generated instrumentation, raw screenshots and all timing evidence stay in the external output directory.

The handoff report records the final measured results and exact source hashes. Full image pixel equivalence, arbitrary offscreen exact geometry before measurement, whole-app 60fps under load, and all-DPI native parity are not claimed.

## Release 0.1.4.7 verification

The integrated release passed 59 unit tests (four separate environment/benchmark checks ignored), 1397 geometry checks, and all 47 application states compared with the original Explorer. The independent source probe compared 708 native item rectangles with zero coordinate differences. Ordinary context clicks, rectangle selection, immediate scrolling and file commands passed 128 GUI checks; the final build repeated all 65 file-view checks after adding the new-tab pause hook.

The 100k mixed ASCII/Cyrillic/Japanese filename model produced these measurements. Entry construction is outside the timed paint. Settlement is the duration of the entire background measurement, rather than an interface-blocking call.

| Mode / icon size | First paint | Complete background settlement | Maximum paint during settlement |
| --- | ---: | ---: | ---: |
| Icons / 48 | 67.95 ms | 60.46 s | 103.94 ms |
| Icons / 96 | 36.98 ms | 57.52 s | 70.36 ms |
| Icons / 256 | 2.12 ms | 34.18 s | 5.05 ms |
| List / 16 | 71.79 ms | 4.13 s | 57.08 ms |

The maximum UI scheduling/adoption call was 0.1855 ms. An additional owned native window performed 305 paints (maximum 67.18 ms) and 160 wheel/zoom dispatch measurements (maximum 110.66 ms). These hidden-desktop observations establish responsiveness for this run, not a general frame-rate guarantee or visible-compositor performance.

Evidence: `C:\Users\PC\RustExplorer-References\parity-20261217\release-0.1.4.7-geometry-source`, `release-0.1.4.7-geometry-ui`, and the corresponding context/selection/scroll/file-view directories. The model is in memory; the probe does not create 100k physical files.
