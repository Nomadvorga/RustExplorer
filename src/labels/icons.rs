use super::*;
use windows_numerics::Vector2;

pub struct CommandIcon<'a> {
    id: &'a str,
    glyph: &'a str,
    rect: RECT,
    ink: u32,
    accent: u32,
    active: bool,
    toolbar: bool,
}

impl<'a> CommandIcon<'a> {
    pub fn muted(mut self, ink: u32) -> Self {
        self.ink = ink;
        self.accent = ink;
        self.active = false;
        self
    }

    pub fn radio(rect: RECT, ink: u32) -> Self {
        Self {
            id: "radio",
            glyph: "\u{e91f}",
            rect,
            ink,
            accent: ink,
            active: false,
            toolbar: false,
        }
    }
    pub fn flyout(
        id: &'a str,
        glyph: &'a str,
        rect: RECT,
        dark: bool,
        accent: u32,
    ) -> Option<Self> {
        // Context menus retain Shell dispatch IDs; only normalize their artwork.
        let id = match id {
            "shell100" => "cut",
            "shell101" => "copy",
            "shell102" => "rename",
            "shell103" => "share",
            "shell104" => "delete",
            "shell3" if glyph == "\u{e72d}" => "share",
            "shell5" if glyph == "\u{e734}" => "favorite",
            "shell6" if glyph == "\u{f012}" => "zip",
            "shell7" if glyph == "\u{e71b}" => "copypath",
            "shell8" if glyph == "\u{e90f}" => "properties",
            "shell0" if glyph == "\u{e8a9}" => "view",
            "shell1" if glyph == "\u{e8cb}" => "sort",
            _ => id,
        };
        // QueryContextMenu uses numeric positions instead of the deferred IDs.
        // Restrict glyph aliases to context IDs so view-mode and app glyphs keep
        // their own artwork. Real Shell images take precedence in the caller.
        let context = id.parse::<u32>().is_ok()
            || id.starts_with("shell")
            || matches!(id, "app:newtab" | "app:newwindow");
        let id = if context {
            match glyph {
                "\u{e8c6}" => "cut",
                "\u{e8c8}" => "copy",
                "\u{e8ac}" => "rename",
                "\u{e72d}" => "share",
                "\u{e74d}" => "delete",
                "\u{e718}" => "pin",
                "\u{e77a}" => "unpin",
                "\u{e71b}" => "copypath",
                "\u{e90f}" => "properties",
                "\u{f012}" => "zip",
                "\u{e8f1}" => "newtab",
                "\u{e8a7}" => "newwindow",
                "\u{e8cb}" => "sort",
                _ => id,
            }
        } else if id == "more" && glyph == "\u{e8a7}" {
            "context:more"
        } else {
            id
        };
        match id {
            "mode:0" | "mode:1" | "mode:2" | "mode:3" | "mode:4" | "mode:5" | "mode:6"
            | "mode:7" | "view" | "panel" | "preview" | "selectall" | "deselect" | "invert"
            | "favorite" | "pin" | "unpin" | "copypath" | "zip" | "options" | "properties"
            | "cut" | "copy" | "paste" | "rename" | "share" | "delete" | "sort" | "newtab"
            | "newwindow" | "context:more" => Some(Self {
                id,
                glyph,
                rect,
                ink: if dark { 0xdfdfe0 } else { 0x292929 },
                accent,
                active: false,
                toolbar: false,
            }),
            _ => None,
        }
    }
    pub fn new(app: &App, id: &'static str, glyph: &'static str, x: i32, enabled: bool) -> Self {
        let color = |ink: u32| {
            if enabled {
                return ink;
            }
            let bg = if app.dark { 25 } else { 255 };
            [0, 8, 16]
                .into_iter()
                .map(|s| {
                    let c = (ink >> s) & 255u32;
                    ((c * 36 + bg * 64 + 50) / 100) << s
                })
                .sum()
        };
        Self {
            id,
            glyph,
            rect: app.header_rect(x - 8, 105, 16, 16),
            ink: color(if app.dark { 0xdfdfe0 } else { 0x292929 }),
            accent: color(app.accent),
            active: id == "filter" && app.on_home() && app.tab().home.filter_index() != 0,
            toolbar: true,
        }
    }

    pub(super) unsafe fn fallback(&self, dc: HDC) {
        paint::text(
            dc,
            self.rect,
            self.glyph,
            self.ink,
            self.rect.bottom - self.rect.top,
            true,
            false,
        );
    }

    pub(super) unsafe fn draw(&self, r: &Renderer) {
        // Coordinates denote pixel centres on a 16-DIP grid.
        let scale = (self.rect.right - self.rect.left) as f32 / 16.;
        let point = |x: f32, y: f32| Vector2 {
            X: self.rect.left as f32 + (x + 0.5) * scale,
            Y: self.rect.top as f32 + (y + 0.5) * scale,
        };
        let line = |x, y, u, v| {
            r.target
                .DrawLine(point(x, y), point(u, v), &r.brush, scale, &r.stroke)
        };
        let path = |p: &[(f32, f32)]| {
            for s in p.windows(2) {
                line(s[0].0, s[0].1, s[1].0, s[1].1);
            }
        };
        let circle = |x, y, radius: f32| {
            let radius = radius * scale;
            let shape = D2D1_ELLIPSE {
                point: point(x, y),
                radiusX: radius,
                radiusY: radius,
            };
            if matches!(self.id, "more" | "radio") {
                r.target.FillEllipse(&shape, &r.brush);
            } else {
                r.target.DrawEllipse(&shape, &r.brush, scale, None);
            }
        };
        let frame = |x, y, u, v, radius: f32| {
            let a = point(x, y);
            let b = point(u, v);
            r.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: a.X,
                        top: a.Y,
                        right: b.X,
                        bottom: b.Y,
                    },
                    radiusX: radius * scale,
                    radiusY: radius * scale,
                },
                &r.brush,
                scale,
                None,
            );
        };
        r.color(self.ink);
        match self.id {
            "radio" => circle(7.5, 7.5, 2.5),
            "new" => {
                circle(8., 7., 7.);
                r.color(self.accent);
                line(5., 7., 11., 7.);
                line(8., 4., 8., 10.);
            }
            "cut" => {
                line(3., 0., 10., 10.7);
                line(12., 0., 5., 10.7);
                r.color(self.accent);
                circle(4., 12.5, 2.5);
                circle(11., 12.5, 2.5);
            }
            "copy" => {
                path(&[
                    (4., 4.),
                    (3., 4.),
                    (1.6, 4.6),
                    (1., 6.),
                    (1., 12.),
                    (1.6, 13.4),
                    (3., 14.),
                    (7., 14.),
                    (8., 13.3),
                ]);
                r.color(self.accent);
                frame(6., 1., 14., 11., 2.);
            }
            "paste" => {
                path(&[
                    (4., 15.),
                    (2., 15.),
                    (1., 14.),
                    (1., 2.),
                    (2., 1.),
                    (4., 1.),
                ]);
                frame(4., 0., 9., 2., 1.);
                path(&[(9., 1.), (11., 1.), (12., 2.), (12., 3.)]);
                r.color(self.accent);
                frame(7., 5., 14., 15., 1.5);
            }
            "rename" => {
                path(&[
                    (8., 2.),
                    (2., 2.),
                    (0.6, 2.6),
                    (0., 4.),
                    (0., 11.),
                    (0.6, 12.4),
                    (2., 13.),
                    (8., 13.),
                ]);
                path(&[
                    (13., 2.),
                    (14.4, 2.6),
                    (15., 4.),
                    (15., 11.),
                    (14.4, 12.4),
                    (13., 13.),
                ]);
                r.color(self.accent);
                path(&[(2.5, 10.), (5., 4.), (7.5, 10.)]);
                line(3.5, 8., 6.5, 8.);
                line(10., 0., 10., 15.);
                for y in [0., 15.] {
                    line(8., y, 12., y);
                }
            }
            "share" => {
                path(&[
                    (6., 2.),
                    (3., 2.),
                    (1.6, 2.6),
                    (1., 4.),
                    (1., 12.),
                    (1.6, 13.4),
                    (3., 14.),
                    (11., 14.),
                    (12.4, 13.4),
                    (13., 12.),
                    (13., 11.),
                ]);
                r.color(self.accent);
                path(&[
                    (3.5, 10.),
                    (4., 7.7),
                    (5.3, 5.6),
                    (7.3, 4.),
                    (10., 3.5),
                    (10., 1.),
                    (15., 5.5),
                    (10., 10.),
                    (10., 7.5),
                    (7., 7.7),
                    (5., 8.5),
                    (3.5, 10.),
                ]);
            }
            "delete" => {
                line(0., 2., 14., 2.);
                path(&[
                    (5.5, 2.),
                    (6., 0.5),
                    (7., 0.),
                    (8., 0.),
                    (9., 0.5),
                    (9.5, 2.),
                ]);
                path(&[
                    (1., 2.),
                    (2.3, 13.5),
                    (3., 14.6),
                    (4., 15.),
                    (11., 15.),
                    (12., 14.6),
                    (12.7, 13.5),
                    (14., 2.),
                ]);
                for x in [6., 9.] {
                    line(x, 6., x, 11.);
                }
            }
            "filter" => {
                let outline = [
                    (1., 1.),
                    (14., 1.),
                    (15., 2.),
                    (15., 3.),
                    (9., 9.),
                    (9., 15.),
                    (6., 13.),
                    (6., 9.),
                    (0., 3.),
                    (0., 2.),
                    (1., 1.),
                ];
                if self.active {
                    r.color(self.accent);
                    let fill = || -> Result<()> {
                        let geometry = r.target.GetFactory()?.CreatePathGeometry()?;
                        let sink = geometry.Open()?;
                        sink.BeginFigure(
                            point(outline[0].0, outline[0].1),
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        let points: Vec<_> = outline[1..outline.len() - 1]
                            .iter()
                            .map(|&(x, y)| point(x, y))
                            .collect();
                        sink.AddLines(&points);
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink.Close()?;
                        r.target.FillGeometry(&geometry, &r.brush, None);
                        Ok(())
                    };
                    if fill().is_err() {
                        path(&outline);
                    }
                } else {
                    path(&outline);
                }
            }
            "sort" => {
                line(4., 2., 4., 13.);
                path(&[(0., 6.), (4., 2.), (8., 6.)]);
                r.color(self.accent);
                line(11., 2., 11., 13.);
                path(&[(7., 9.), (11., 13.), (15., 9.)]);
            }
            "mode:0" | "mode:1" | "mode:2" => {
                let inset = match self.id {
                    "mode:0" => 1.,
                    "mode:1" => 2.,
                    _ => 3.,
                };
                frame(inset, inset, 15. - inset, 13. - inset, 1.5);
                line(inset, 15. - inset, 15. - inset, 15. - inset);
                if self.id == "mode:2" {
                    line(4., 14., 11., 14.);
                }
            }
            "mode:3" | "deselect" | "selectall" | "invert" => {
                let all = self.id == "selectall";
                let invert = self.id == "invert";
                for x in [1., 9.] {
                    for y in [1., 9.] {
                        let selected = all || (invert && x != y);
                        r.color(if selected { self.accent } else { self.ink });
                        frame(x, y, x + 5., y + 5., 1.5);
                        if selected {
                            for i in 1..5 {
                                line(x + 1., y + i as f32, x + 4., y + i as f32);
                            }
                        }
                    }
                }
                if all || invert {
                    r.color(self.ink);
                    for p in [0., 15.] {
                        for i in [1., 5., 9., 13.] {
                            line(p, i, p, i + 1.);
                            line(i, p, i + 1., p);
                        }
                    }
                }
            }
            "mode:4" => {
                for y in [3., 6., 9., 12.] {
                    line(0., y, 6., y);
                    line(9., y, 15., y);
                }
            }
            "mode:6" | "mode:7" => {
                let tile = self.id == "mode:6";
                for i in 0..if tile { 2 } else { 3 } {
                    let y = if tile {
                        4. + 7. * i as f32
                    } else {
                        2.5 + 5. * i as f32
                    };
                    let d = if tile { 2.5 } else { 1.5 };
                    frame(1., y - d, 1. + 2. * d, y + d, 1.);
                    line(
                        if tile { 9. } else { 7. },
                        y,
                        if i == 1 { 13. } else { 15. },
                        y,
                    );
                }
            }
            "favorite" => {
                r.color(self.accent);
                path(&[
                    (7.5, 0.),
                    (10., 5.),
                    (15., 5.5),
                    (11.3, 9.3),
                    (12.3, 14.7),
                    (7.5, 12.),
                    (2.7, 14.7),
                    (3.7, 9.3),
                    (0., 5.5),
                    (5., 5.),
                    (7.5, 0.),
                ]);
            }
            "pin" | "unpin" => {
                r.color(self.accent);
                line(0., 15., 5., 10.);
                path(&[
                    (1., 7.),
                    (6., 6.),
                    (8., 2.),
                    (8., 1.),
                    (9., 0.),
                    (15., 6.),
                    (14., 7.),
                    (13., 7.),
                    (9., 9.),
                    (8., 14.),
                    (1., 7.),
                ]);
                if self.id == "unpin" {
                    r.color(self.ink);
                    line(0., 0., 15., 15.);
                }
            }
            "copypath" => {
                frame(0., 2., 15., 13., 2.);
                r.color(self.accent);
                for x in [2., 5.] {
                    line(x, 4., x + 2.4, 11.);
                }
                for x in [10., 12.] {
                    line(x, 11., x, 11.1);
                }
            }
            "zip" => {
                path(&[
                    (0., 5.),
                    (0., 3.),
                    (1., 1.),
                    (5., 1.),
                    (7., 3.),
                    (13., 3.),
                    (15., 5.),
                    (15., 12.),
                    (13., 14.),
                    (2., 14.),
                    (0., 12.),
                    (0., 5.),
                    (7., 5.),
                ]);
                r.color(self.accent);
                for y in 4..10 {
                    let x = 10. + (y % 2) as f32;
                    line(x, y as f32, x + 1., y as f32);
                }
                frame(10., 10., 12., 12., 0.5);
            }
            "properties" => {
                path(&[
                    (12., 1.),
                    (10., 1.),
                    (8., 2.),
                    (7., 4.),
                    (7., 7.),
                    (1., 12.),
                    (0.5, 13.5),
                    (1.5, 14.5),
                    (3., 14.),
                    (8., 8.),
                    (11., 8.),
                    (13., 7.),
                    (14., 5.),
                    (14., 3.),
                    (11., 6.),
                    (9., 4.),
                    (12., 1.),
                ]);
            }
            "options" => {
                let mut prev = None;
                for i in 0..=24 {
                    let a = (i as f32 - 0.5) * std::f32::consts::TAU / 24.;
                    let d = if i % 4 < 2 { 7.4 } else { 5.6 };
                    let (x, y) = (7.5 + d * a.cos(), 7.5 + d * a.sin());
                    if let Some((u, v)) = prev {
                        line(u, v, x, y);
                    }
                    prev = Some((x, y));
                }
                r.color(self.accent);
                circle(7.5, 7.5, 2.5);
            }
            "newtab" => {
                frame(3., 1., 14., 12., 1.5);
                path(&[(1., 4.), (1., 13.), (2., 14.), (11., 14.)]);
                r.color(self.accent);
                path(&[(7., 5.), (11., 5.), (11., 9.)]);
                line(6., 10., 11., 5.);
            }
            "newwindow" | "context:more" => {
                path(&[
                    (6., 1.),
                    (2., 1.),
                    (1., 2.),
                    (1., 13.),
                    (2., 14.),
                    (13., 14.),
                    (14., 13.),
                    (14., 9.),
                ]);
                if self.id == "context:more" {
                    path(&[(1., 8.), (5., 8.), (7., 10.), (7., 14.)]);
                }
                r.color(self.accent);
                path(&[(9., 1.), (14., 1.), (14., 6.)]);
                line(7., 8., 14., 1.);
            }
            "view" if self.toolbar => {
                for y in [3., 6., 9., 12.] {
                    line(0., y, 15., y);
                }
            }
            "view" | "mode:5" => {
                for y in [3., 6., 9., 12.] {
                    line(0., y, 15., y);
                }
            }
            "panel" | "preview" => {
                let native_panel = self.toolbar && self.id == "panel";
                let edge = if self.id == "preview" || native_panel {
                    9.
                } else {
                    10.
                };
                let left = if native_panel { 0. } else { 1. };
                path(&[
                    (edge, 2.),
                    (left + 2., 2.),
                    (left + 0.6, 2.6),
                    (left, 4.),
                    (left, 11.),
                    (left + 0.6, 12.4),
                    (left + 2., 13.),
                    (edge, 13.),
                ]);
                if self.id == "preview" {
                    line(edge, 2., edge, 13.);
                }
                r.color(self.accent);
                path(&[
                    (edge, 2.),
                    (13., 2.),
                    (14.4, 2.6),
                    (15., 4.),
                    (15., 11.),
                    (14.4, 12.4),
                    (13., 13.),
                    (edge, 13.),
                ]);
                if self.id == "panel" {
                    line(edge, 2., edge, 13.);
                    for y in [6., 8., 10.] {
                        line(12., y, 13., y);
                    }
                }
            }
            "more" => {
                for x in [1.5, 7.5, 13.5] {
                    circle(x, 8., 1.5);
                }
            }
            _ => unreachable!(),
        }
    }
}
