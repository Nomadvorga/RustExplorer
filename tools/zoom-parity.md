Explorer zoom parity, measured on Windows 11 build 26340 at 96 DPI.

The implementation is in `src/folder_view.rs` (pure per-message transition and item-width metrics) and `src/files/view.rs` (layout, text metrics, painting and navigation). The existing per-folder binary preference format is unchanged.

The upward layout chain is Content `(8,32)` -> Tiles `(6,48)` -> Details `(4,16)` -> List `(3,16)` -> Small icons `(2,16)`. It then follows sizes:

```text
18,20,22,23,25,27,29,31,33,35,38,41,44,47,50,54,58,62,
67,72,77,83,89,95,102,110,118,126,136,145,156,168,180,193,
207,223,239,256
```

Mode 2 applies through size32; larger icons use mode1. The reverse path additionally visits19 and17. The Medium48 menu preset goes up to50 and down to44; Large96 goes up to102 and down to89. Endpoints clamp. Every positive message advances one step, regardless of its magnitude: +1,+60,+120,+240,+360 all advanced96 to102. Negative messages similarly advanced96 to89; two +60 messages advanced96->102->110. Explorer's observed zero-delta branch also advances downward.

Item selection rectangles are separate from grid pitch. At a 903x572 viewport, the representative icon geometries are:

| Size | Short-name item bounds | Column pitch | Row pitch with Document00.txt |
|---:|---:|---:|---:|
| 48 | 74x68 | 80 | 84 |
| 96 | 105x116 | 109 | 117 |
| 256 | 271x276 | 290 | 277 |

Wrapped names add15px per line, up to four lines. Each row uses its own tallest label, and cumulative offsets are cached for painting, hit testing and keyboard reveal. Initial measurement and a changed model/size/column count can visit all entries; unchanged painting and scrolling visit only the viewport. List view fills top-to-bottom, then across columns, and scrolls horizontally. Its label-dependent width is140 with the native Document00.txt fixture, its horizontal pitch150, and vertical pitch33.

The focused GUI regression compares all392 original observations from all eight presets and both directions, checks first-item dimensions/pitch and all available visible item bounds, captures47 screenshots, and verifies fractional/multiple-detent messages, separate-folder navigation, and process-restart persistence. It creates only its own fixtures on a hidden RustParity desktop and removes their RustExplorer view-preference records after closing its own process.

Run after building the executable:

```powershell
$env:RE_EXE='C:\Users\PC\RustExplorer\target\debug\RustExplorer.exe'
$env:RE_UI_OUT='C:\Users\PC\RustExplorer-References\parity-20261217\zoom\rust-final'
& .\tools\ui-isolated.ps1 -Script .\tools\zoom-parity-check.ps1 -Log "$env:RE_UI_OUT.log"
```

`zoom-parity-check.ps1` accepts `-Reference` for a different genuine Explorer measurement directory; the default points to this session's retained evidence. Strict geometry checks are enabled by default. Native List's initial all-presets measurement omitted the next-column UIA rectangle, so the test uses the supplementary native150px pitch rather than that zero-valued CSV field. Partially visible native rectangles are clipped to the viewport before comparison to RustExplorer's UIA rectangles.

Evidence is retained outside the repository in `C:\Users\PC\RustExplorer-References\parity-20261217\zoom`:

- `native-all`:392 original observations,47 native screenshots, UIA geometry, sequences and repeatability report.
- `native-extra`:113 observations of imported sizes, unusual wheel messages, three widths and short/long names.
- `native-sweep/sweep.csv`:all241 integer sizes16..256, checked in both directions; all482 transitions agree with the implementation's74 buckets.
- `native-summary.md`:native findings and measurement safeguards.
- `integration-notes.md`:the small parent-owned call-site changes described below, plus the separate image-extraction findings.

Parent integration points:

- `Page.item_rect`, `visible`, `scroll_state` and `scroll_to` keep their signatures. `content_bounds()` returns the content clip; `horizontal()` is true for List. The scroll-state pair describes the active axis.
- Call `page.invalidate_layout()` after `State::receive`, `append_search`, and both direct `model.set_sort` paths. The cache detects address/count, mode, size and DPI changes itself; a same-count in-place rename/reorder/replacement needs this explicit invalidation.
- Route List's UIA scroll properties and setters through the horizontal axis. The current provider assumes vertical scrolling.
- The separate native-namespace `browser.rs::View::zoom` should call `folder_view::zoom` if the release also needs virtual Shell views to share the exact measured table.

Regular wheel input remains immediate; no Motion state, animation timer or deferred scroll step was added. Only96DPI, standard density and the current native icon-label font were directly measured. Higher DPI scales the geometry and queries the icon-label font for that DPI; it has not been compared to native screenshots here.

This change establishes zoom transitions and layout parity. Existing `media.rs` still requests only16/32px fallback icons and magnifies them at large sizes, and starts thumbnails only at48; its bitmap destination also lacks Explorer's inner thumbnail margins. These separate parent-owned extraction/rendering changes are described with measured footprints in `integration-notes.md`. Full icon-pixel parity is therefore not claimed by this patch.
