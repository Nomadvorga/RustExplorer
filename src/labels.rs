use super::*;
mod icons;
pub use icons::CommandIcon;
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
    Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Face {
    #[default]
    Standard,
    Home,
    Centered,
    Symbol,
}

pub struct Label {
    rect: RECT,
    value: Vec<u16>,
    color: u32,
    size: i32,
    bold: bool,
    ellipsis: bool,
    face: Face,
    opacity: u8,
}

impl Label {
    pub fn new(rect: RECT, value: &str, color: u32, size: i32, bold: bool) -> Self {
        Self {
            rect,
            value: value.encode_utf16().collect(),
            color,
            size,
            bold,
            ellipsis: true,
            face: Face::Standard,
            opacity: 255,
        }
    }

    pub fn clipped(mut self) -> Self {
        self.ellipsis = false;
        self
    }

    pub fn home(mut self, opacity: u8) -> Self {
        self.face = Face::Home;
        self.opacity = opacity;
        self
    }

    pub fn centered(mut self) -> Self {
        self.face = Face::Centered;
        self
    }

    pub fn symbol(mut self) -> Self {
        self.face = Face::Symbol;
        self.ellipsis = false;
        self
    }
}

pub struct Renderer {
    factory: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    stroke: ID2D1StrokeStyle,
    formats: std::collections::HashMap<(i32, bool, bool, Face), IDWriteTextFormat>,
    widths: std::collections::HashMap<String, f32>,
    measured_size: i32,
}

impl Renderer {
    pub unsafe fn new() -> Result<Self> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.,
            dpiY: 96.,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
        let stroke = d2d.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.,
                ..Default::default()
            },
            None,
        )?;
        Ok(Self {
            factory: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            target,
            brush,
            stroke,
            formats: Default::default(),
            widths: Default::default(),
            measured_size: 0,
        })
    }

    unsafe fn format(
        &mut self,
        size: i32,
        bold: bool,
        ellipsis: bool,
        face: Face,
    ) -> Result<&IDWriteTextFormat> {
        let key = (size, bold, ellipsis, face);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.formats.entry(key) {
            let format = self.factory.CreateTextFormat(
                match face {
                    Face::Standard => w!("Segoe UI Variable Text"),
                    Face::Symbol => w!("Segoe Fluent Icons"),
                    _ => w!("Segoe UI Variable"),
                },
                None,
                if bold && face == Face::Centered {
                    DWRITE_FONT_WEIGHT_BOLD
                } else if bold {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                w!("ru-RU"),
            )?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            if matches!(face, Face::Centered | Face::Symbol) {
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            if ellipsis {
                let sign = self.factory.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &sign,
                )?;
            }
            entry.insert(format);
        }
        Ok(&self.formats[&key])
    }

    pub unsafe fn width(&mut self, value: &str, size: i32) -> Result<f32> {
        if self.measured_size != size {
            self.widths.clear();
            self.measured_size = size;
        }
        if let Some(width) = self.widths.get(value) {
            return Ok(*width);
        }
        let format = self.format(size, false, false, Face::Standard)?.clone();
        let layout = self.factory.CreateTextLayout(
            &value.encode_utf16().collect::<Vec<_>>(),
            &format,
            65536.,
            size as f32 * 2.,
        )?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        if self.widths.len() >= 512 {
            self.widths.clear();
        }
        self.widths
            .insert(value.into(), metrics.widthIncludingTrailingWhitespace);
        Ok(metrics.widthIncludingTrailingWhitespace)
    }

    unsafe fn color(&self, color: u32) {
        let channel = |shift: u32| ((color >> shift) & 255) as f32 / 255.;
        self.brush.SetColor(&D2D1_COLOR_F {
            r: channel(0),
            g: channel(8),
            b: channel(16),
            a: 1.,
        });
    }

    unsafe fn draw(
        &mut self,
        dc: HDC,
        bounds: RECT,
        labels: &[Label],
        icons: &[CommandIcon],
    ) -> Result<()> {
        let mut clip = RECT::default();
        GetClipBox(dc, &mut clip);
        let visible = |rect: RECT| {
            rect.left + bounds.left < clip.right
                && rect.right + bounds.left > clip.left
                && rect.top + bounds.top < clip.bottom
                && rect.bottom + bounds.top > clip.top
        };
        for label in labels {
            if !visible(label.rect) {
                continue;
            }
            self.format(label.size, label.bold, label.ellipsis, label.face)?;
        }
        self.target.BindDC(dc, &bounds)?;
        self.target.BeginDraw();
        for icon in icons {
            icon.draw(self);
        }
        for label in labels {
            let r = label.rect;
            if !visible(r) {
                continue;
            }
            self.color(label.color);
            self.brush.SetOpacity(label.opacity as f32 / 255.);
            self.target.DrawText(
                &label.value,
                &self.formats[&(label.size, label.bold, label.ellipsis, label.face)],
                &D2D_RECT_F {
                    left: r.left as f32,
                    top: r.top as f32,
                    right: r.right as f32,
                    bottom: r.bottom as f32,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        self.brush.SetOpacity(1.);
        self.target.EndDraw(None, None)
    }
}

pub unsafe fn draw(
    renderer: &mut Option<Renderer>,
    dc: HDC,
    bounds: RECT,
    labels: &[Label],
    icons: &[CommandIcon],
) {
    if let Some(active) = renderer {
        if active.draw(dc, bounds, labels, icons).is_ok() {
            return;
        }
        *renderer = Renderer::new().ok();
    }
    for icon in icons {
        icon.fallback(dc);
    }
    for l in labels {
        let mut rect = l.rect;
        OffsetRect(&mut rect, bounds.left, bounds.top);
        paint::text(
            dc,
            rect,
            &String::from_utf16_lossy(&l.value),
            l.color,
            l.size,
            l.face == Face::Symbol,
            l.bold,
        );
    }
}
