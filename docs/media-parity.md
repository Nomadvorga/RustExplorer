# Visible file images

The file view extracts thumbnails and icons on one lazy STA worker. PNG/JPEG and other supported image/video thumbnails start above a16px logical icon size. Folders, text files, executables and failed thumbnail decodes use requested-size Shell icons instead of magnifying the small `SHGetFileInfo` result. The existing small-icon path remains a fallback if the image factory fails.

`IShellItemImageFactory::GetImage` can return a smaller existing thumbnail when `SIIGBF_INCACHEONLY` succeeds. For a local file, a cached result below the requested edge now triggers a normal extraction at that edge. The request/cache key still contains the full requested physical edge, path, timestamp and size for thumbnails. A 24×12 source can remain 24×12; a 512×512 source must not stay at 32×32 as the user zooms to 256.

Bitmap extraction, pixel access and alpha conversion happen on the worker. Shell's straight-alpha bitmap is copied into an exclusively owned premultiplied32-bit DIB, then rendered with `AlphaBlend`. Icons retain their intrinsic transparent margins. Thumbnail margins apply only after an actual thumbnail succeeds, including when a thumbnail request falls back to an icon. Both dark and light backgrounds are covered by the focused regression.

The queue remains limited to80 pending requests, the completed-result channel to8 images, and the cache to256 entries or16MiB. Only the caller's visible indices produce requests. The worker sleeps on its condition variable when idle, and a hidden tab can block on the bounded result channel. No UI timer or animation is involved. HBITMAP/HICON ownership stays exclusive and moves to the UI only after extraction/conversion finishes.

Offline, recall-on-open and recall-on-data-access attributes retain the no-decode guard. Cached thumbnails may be used at any available resolution; otherwise the icon factory is restricted to memory-only work and the final icon fallback uses file attributes. This guard was reviewed and retained; the regression uses owned local files, not a live cloud provider.

## View integration

Call this immediately before the existing `Media::prepare` call in `Page::paint`:

```rust
self.media.set_view(self.mode, self.scale);
```

The integration is included in 0.1.4.5. `set_view` supplies the logical/physical distinction at higher DPI and the alignment difference between icon grids and the other views. The existing `prepare` and `draw` arguments stay the same.

At 96 DPI, measured square-thumbnail ink is edge−3 through 48 px, edge−6 through 96 px, and edge−12 above 96 px. In icon grids the ink starts at y=2/4/6 and shorter landscape images align to the same bottom. Small/List/Tiles/Content thumbnails use vertical centering. Small sources keep their own dimensions. File/folder icon canvases have the measured 2 px vertical offset in icon grids and do not receive thumbnail insets. Margins scale using the supplied view DPI; exact higher-DPI screenshots have not been compared.

## Focused regression

Build the application with its own target directory, then run:

```powershell
$env:CARGO_TARGET_DIR = 'C:\Users\PC\AppData\Local\Temp\opencode\media-parity-target'
cargo build --bin RustExplorer
cargo test --bin RustExplorer files::media::tests -- --test-threads=1
.\tools\media-parity-check.ps1 `
  -Out 'C:\Users\PC\RustExplorer-References\parity-20261217\zoom\media-final' `
  -DependencyDirectory "$env:CARGO_TARGET_DIR\debug\deps" `
  -Reference 'C:\Users\PC\RustExplorer-References\parity-20261217\zoom\media-native3' `
  -Video 'C:\Users\PC\RustExplorer-References\parity-20261217\capture\fixtures\Video.mp4'
```

`-Out` can instead come from `RE_UI_OUT`; `-DependencyDirectory` can come from `RE_MEDIA_DEPS`. `-Video` is optional and must name a valid owned MP4 fixture. The tool creates its own PNG/JPEG, folder, text, executable, broken-PNG and alpha-PNG fixtures. It compiles the actual media source with a narrow offscreen probe; bitmap/icon owner wrappers mirror the application's existing owners. It does not launch Explorer, inject input or alter view preferences. Generated source, source hash, executable, extraction metadata, checks, screenshots and raw bitmaps remain in the external evidence directory.

Checks cover requested icon resolution at48..256, progressive thumbnail resolution after priming small cache entries, failed-decoder fallback, premultiplied channel invariants, semitransparent pixel colors on dark/light backgrounds, successful GDI drawing, request/cache bounds,100k total entries with only visible requests, and idle worker CPU/queue state. The three Rust tests also check cache identity, thumbnail placement and bitmap-copy ownership/alpha conversion.

`-Reference` reads previously measured native `footprints.csv`. `comparison.csv` retains every matching observation, including exceptions. Strict comparison is on by default for stable image/icon observations at33..256px, with a1px tolerance. It excludes the video filmstrip and the separately recorded49px JPEG/tiny-image anomalies. `-StrictReference:$false` retains comparisons without rejecting a geometry mismatch. Extraction success is not a claim of whole-image pixel parity.

Release 0.1.4.5 verification passed 564 focused checks: 517 extraction/rendering/worker checks and 47 native footprint comparisons. The 47 comparisons have a maximum 1 px difference (the 49 px portrait); the other 46 match exactly. The actual release application additionally passed 21 native footprint comparisons across 48, 96 and 256 px with zero coordinate/size differences for PNG/JPEG, small images, folder, text and executable icons. Video comparisons remain in the CSV with `Checked=False`. Three targeted Rust tests pass as part of the complete release test run. Evidence is in `C:\Users\PC\RustExplorer-References\parity-20261217\release-0.1.4.5-media-source` and `zoom\release-0.1.4.5-media-gui`. The earlier isolated evidence in `media-final` and `media-gui2` is retained separately.

## Native evidence and limits

External native references are under `C:\Users\PC\RustExplorer-References\parity-20261217\zoom`:

- `media-native3`:80 observations across10 requested sizes, screenshots, UIA item geometry, and corrected icon/colored-image footprints. The reference is Windows build10.0.26340.0,96DPI, current dark theme/font.
- `media-native4`:72 repeated observations with a longer settle interval, reproducing the49px JPEG/tiny-image differences.
- `media-native-wheel`:24 observations after explicit wheel transitions, showing that Small-icon thumbnail/icon presentation also depends on the preceding native view transition. Initial direct17px captures can contain unpainted file icons; these are retained as evidence, not copied as blank output.
- `media-shell-probe`:260 raw factory outputs documenting bitmap dimensions and straight-alpha samples.
- `native-all`:the earlier47-state zoom fixture, including small image thumbnails. It remains independently available and is not overwritten by this focused media test.

Square PNG ink matches the stable 33,48,49,96,97,128,256 px observations. Landscape JPEG, portrait PNG and a 24×12 PNG match 33,48,96,97,128,256 px footprints. At 49 px, native produced 38×19 JPEG and 16×8 tiny-image ink; this renderer produces 43×21 and 24×12 respectively, and the portrait differs by 1 px. These intermediate-size anomalies remain visible in the comparison CSV.

Video extraction is verified using a valid 240×160 MP4 and draws a raw frame. Explorer adds a filmstrip and changes its presentation bounds. At 256 px the native decorated footprint is 232×164, while the raw-frame renderer is 240×160; filmstrip decoration is a separate follow-up. No full video-pixel parity or global icon-pixel equivalence is claimed. Unsupported codecs/providers continue to use their Shell icon.

The separate `view-performance.md` outside the repository records the requested100k-name measurement investigation. It confirms a large synchronous `Page::measure` cost and proposes worker scheduling, width-keyed caching and an explicit exact/provisional geometry model. This media change does not implement that view follow-up.
