// Standalone source-probe host. All viewport/measurement/media implementation
// comes from the current source; the owners and paint helpers match the app.
#![allow(dead_code, unused_must_use)]
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
const WM_APP_FILES_MEDIA: u32 = 0x8000 + 49;
const HOME: &str = "geometry-probe-home";
mod gallery {
    pub const PATH: &str = "geometry-probe-gallery";
}
mod preview {
    use super::*;
    pub struct Bitmap(pub HBITMAP);
    unsafe impl Send for Bitmap {}
    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.0.into());
            }
        }
    }
}
mod sidebar {
    use super::*;
    pub struct Icon(pub HICON);
    unsafe impl Send for Icon {}
    impl Drop for Icon {
        fn drop(&mut self) {
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
}
mod paint {
    use super::*;
    pub unsafe fn font(size: i32, glyph: bool, bold: bool) -> HFONT {
        CreateFontW(
            -size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            if glyph {
                windows::core::w!("Segoe Fluent Icons")
            } else if bold {
                windows::core::w!("Segoe UI Semibold")
            } else {
                windows::core::w!("Segoe UI")
            },
        )
    }
    pub unsafe fn fill(dc: HDC, r: RECT, c: u32, radius: i32) {
        let b = CreateSolidBrush(COLORREF(c));
        if radius > 0 {
            let old = SelectObject(dc, b.into());
            let pen = SelectObject(dc, GetStockObject(NULL_PEN));
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
            SelectObject(dc, pen);
            SelectObject(dc, old);
        } else {
            FillRect(dc, &r, b);
        }
        DeleteObject(b.into());
    }
}
#[path = "__FOLDER__"]
mod folder_view;
#[path = "__OPTIONS__"]
mod options;
#[path = "__DIAGNOSTICS__"]
mod diagnostics;
mod files {
    pub mod model {
        #[derive(Clone)]
        pub struct Entry {
            pub path: std::path::PathBuf,
            // Keep operation identity separate from the current display policy.
            pub name: String,
            pub label: String,
            pub is_dir: bool,
            pub attributes: u32,
            pub size: u64,
            pub modified: u64,
        }
    }
    #[path = "__INPUT__"]
    pub mod input;
    #[path = "__MEDIA__"]
    pub mod media;
    #[path = "__REFERENCE__"]
    pub mod reference;
    #[path = "__VIEW__"]
    pub mod view;
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    unsafe {
        files::view::geometry_probe(
            std::path::Path::new(&args[1]),
            args.get(2).is_some_and(|s| s == "windowed"),
        );
    }
}
