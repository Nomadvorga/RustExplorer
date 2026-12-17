//! An indexed viewport backed by cancellable asynchronous Shell text metrics.
//! Paint, wheel and rectangle lookup never measure the directory synchronously.
use super::{media::Media, model::Entry};
use crate::options::{Key, Settings};
use std::{collections::BTreeSet, sync::Arc, time::Instant};
#[path = "geometry.rs"]
mod geometry;
use windows::Win32::{
    Foundation::*, Graphics::Gdi::*, System::Time::FileTimeToSystemTime,
    UI::Input::KeyboardAndMouse::*,
};

struct Fonts {
    main: HFONT,
    small: HFONT,
    dpi: i32,
    metric: geometry::Font,
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.main.into());
            DeleteObject(self.small.into());
        }
    }
}
pub struct Page {
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    pub mode: i32,
    pub size: i32,
    anchor: Option<usize>,
    body: RECT,
    content: RECT,
    count: usize,
    entries_identity: usize,
    scale: f32,
    scroll: f64,
    limit: f64,
    row: i32,
    columns: usize,
    cell: i32,
    item_width: i32,
    rows_per_column: usize,
    text_width: i32,
    snapshot: Option<Arc<geometry::Snapshot>>,
    metrics: geometry::Metrics,
    generation: u64,
    ticket: u64,
    frozen: bool,
    external_frozen: bool,
    destination: Option<usize>,
    reveal: bool,
    loading: bool,
    layout_measured: Option<(i32, i32, i32, i32, usize, i32, i32, i32)>,
    visible: Vec<(usize, RECT)>,
    fonts: Option<Fonts>,
    media: Media,
    dragging: Option<(i32, f64)>,
    thumb: RECT,
    typed: String,
    typed_at: Option<Instant>,
    settings: Settings,
    details_columns: Vec<crate::folder_view::ColumnSetting>,
    resizing: Option<(usize, i32, u16)>,
    grouped: bool,
    group_starts: Vec<(usize, String)>,
    groups_identity: (usize, usize),
}
impl Default for Page {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(),
            cursor: None,
            mode: 4,
            size: 16,
            anchor: None,
            body: RECT::default(),
            content: RECT::default(),
            count: 0,
            entries_identity: 0,
            scale: 1.,
            scroll: 0.,
            limit: 0.,
            row: 24,
            columns: 1,
            cell: 0,
            item_width: 0,
            rows_per_column: 1,
            text_width: 88,
            snapshot: None,
            metrics: geometry::Metrics::default(),
            generation: 0,
            ticket: 0,
            frozen: false,
            external_frozen: false,
            destination: None,
            reveal: false,
            loading: false,
            layout_measured: None,
            visible: Vec::new(),
            fonts: None,
            media: Media::default(),
            dragging: None,
            thumb: RECT::default(),
            typed: String::new(),
            typed_at: None,
            settings: Settings::default(),
            details_columns: crate::folder_view::default_columns(None),
            resizing: None,
            grouped: false,
            group_starts: Vec::new(),
            groups_identity: (0, 0),
        }
    }
}
impl Page {
    pub fn set_owner(&mut self, owner: HWND) {
        self.media.owner(owner);
        self.metrics.owner(owner);
    }
    pub fn set_settings(&mut self, settings: Settings) {
        let layout = [Key::Compact, Key::ItemCheckboxes]
            .iter()
            .any(|key| self.settings.value(*key) != settings.value(*key));
        self.settings = settings;
        self.media.set_icons_only(settings.enabled(Key::IconsOnly));
        if layout {
            self.invalidate_layout();
        }
    }
    pub fn set_details_columns(&mut self, columns: Vec<crate::folder_view::ColumnSetting>) {
        if columns.is_empty() {
            return;
        }
        self.details_columns = columns;
        self.layout_measured = None;
    }
    pub fn details_columns(&self) -> &[crate::folder_view::ColumnSetting] {
        &self.details_columns
    }
    pub fn set_grouped(&mut self, grouped: bool) {
        if self.grouped != grouped {
            self.grouped = grouped;
            self.group_starts.clear();
            self.groups_identity = (0, 0);
            self.layout_measured = None;
        }
    }
    pub fn grouped(&self) -> bool {
        self.grouped
    }
    fn update_groups(&mut self, entries: &[Entry]) {
        let identity = (entries.as_ptr() as usize, entries.len());
        if identity == self.groups_identity {
            return;
        }
        self.groups_identity = identity;
        if !self.grouped || self.mode != 4 {
            if !self.group_starts.is_empty() {
                self.group_starts.clear();
                self.layout_measured = None;
            }
            return;
        }
        let mut next = Vec::new();
        let mut previous = None;
        for (index, entry) in entries.iter().enumerate() {
            let (key, label) = crate::files::modified_group(entry);
            if previous != Some(key) {
                next.push((index, label.to_owned()));
                previous = Some(key);
            }
        }
        if next != self.group_starts {
            self.group_starts = next;
            self.layout_measured = None;
        }
    }
    fn group_pitch(&self) -> i32 {
        self.px(26).max(1)
    }
    fn groups_before(&self, index: usize) -> usize {
        self.group_starts
            .partition_point(|(start, _)| *start <= index)
    }
    fn entry_top(&self, index: usize) -> f64 {
        let row = index / self.columns.max(1);
        self.row_top(row) + (self.groups_before(index) as i32 * self.group_pitch()) as f64
    }
    fn index_at_offset(&self, offset: f64) -> usize {
        if !self.grouped || self.mode != 4 || self.count == 0 {
            return (offset.max(0.) / self.row.max(1) as f64).floor() as usize;
        }
        let target = offset.max(0.);
        let mut low = 0usize;
        let mut high = self.count;
        while low < high {
            let middle = low + (high - low) / 2;
            if self.entry_top(middle) + self.row as f64 <= target {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.min(self.count)
    }
    pub fn details_resize_hit(&self, point: POINT) -> Option<usize> {
        if self.mode != 4 || !(self.body.top..self.content.top).contains(&point.y) {
            return None;
        }
        self.detail_rects()
            .iter()
            .enumerate()
            .filter(|(visible_index, (_, _, rect))| {
                *visible_index + 1 < self.details_columns.iter().filter(|c| c.visible).count()
                    && (point.x - rect.right).abs() <= self.px(4)
            })
            .map(|(_, (index, _, _))| *index)
            .next()
    }
    pub fn begin_details_resize(&mut self, index: usize, point: POINT) -> bool {
        let Some(column) = self.details_columns.get(index).copied() else {
            return false;
        };
        let Some((_, _, _)) = self
            .detail_rects()
            .into_iter()
            .find(|(column_index, _, _)| *column_index == index)
        else {
            return false;
        };
        if !column.visible || point.y < self.body.top || point.y >= self.content.top {
            return false;
        }
        self.resizing = Some((index, point.x, column.width));
        true
    }
    pub fn resize_details(&mut self, point: POINT) -> bool {
        let Some((index, start_x, start_width)) = self.resizing else {
            return false;
        };
        let width = i32::from(start_width) + point.x - start_x;
        let width = width.clamp(self.px(48), self.px(1200)) as u16;
        if let Some(column) = self.details_columns.get_mut(index) {
            if column.width == width {
                return true;
            }
            column.width = width;
            self.layout_measured = None;
        }
        true
    }
    pub fn end_details_resize(&mut self) -> bool {
        let active = self.resizing.take().is_some();
        active
    }
    fn detail_rects(&self) -> Vec<(usize, crate::folder_view::Column, RECT)> {
        let mut result = Vec::new();
        let mut left = self.content.left;
        let available = (self.content.right - self.content.left).max(1);
        let total: i32 = self
            .details_columns
            .iter()
            .filter(|c| c.visible)
            .map(|c| i32::from(c.width))
            .sum();
        let extra = (available - total).max(0);
        let last = self.details_columns.iter().rposition(|c| c.visible);
        for (index, column) in self.details_columns.iter().enumerate() {
            if !column.visible {
                continue;
            }
            let mut width = i32::from(column.width);
            if Some(index) == last {
                width += extra;
            }
            let right = (left + width).min(self.content.right);
            result.push((
                index,
                column.column,
                RECT {
                    left,
                    top: self.body.top,
                    right,
                    bottom: self.content.bottom,
                },
            ));
            left = right;
        }
        result
    }
    pub fn checkboxes(&self) -> bool {
        self.settings.enabled(Key::ItemCheckboxes)
    }
    pub fn checkbox_rect(&self, index: usize) -> Option<RECT> {
        let item = self.item_rect(index)?;
        let mut rect = self.settings.checkbox_rect(item, self.scale)?;
        if self.mode != 1 {
            let edge = rect.bottom - rect.top;
            rect.top = item.top + (item.bottom - item.top - edge) / 2;
            rect.bottom = rect.top + edge;
        }
        Some(rect)
    }
    pub fn checkbox_hit(&self, index: usize, point: POINT) -> bool {
        inside(self.content, point) && self.checkbox_rect(index).is_some_and(|r| inside(r, point))
    }
    pub fn label_rect(&self, index: usize) -> Option<RECT> {
        let rect = self.item_rect(index)?;
        if self.mode == 1 {
            return Some(RECT {
                left: rect.left + self.px(7),
                top: rect.top + self.px(self.size + 2),
                right: rect.right - self.px(7),
                bottom: rect.bottom,
            });
        }
        let left = match self.mode {
            2 => 32 + self.size,
            3 => 48,
            4 => 22 + self.settings.checkbox_gutter_96(),
            6 => 55 + self.settings.checkbox_gutter_96(),
            8 => 68,
            _ => 22,
        };
        Some(RECT {
            left: rect.left + self.px(left),
            ..rect
        })
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }
    fn layout(&mut self) {
        let signature = (
            self.body.left,
            self.body.top,
            self.body.right,
            self.body.bottom,
            self.count,
            self.mode,
            self.size,
            self.px(100),
        );
        if self.layout_measured == Some(signature) {
            self.scroll = self.scroll.clamp(0., self.limit);
            return;
        }
        self.layout_measured = Some(signature);
        self.content = self.body;
        self.content.left += self.px(14);
        self.content.top += self.px(6);
        if self.mode == 4 {
            self.content.top += self.px(25);
        }
        self.row = self
            .px(match self.mode {
                1 => self.size + 21,
                2 => {
                    self.size
                        + if self.settings.enabled(Key::Compact) {
                            5
                        } else {
                            15
                        }
                }
                3 => {
                    if self.settings.enabled(Key::Compact) {
                        21
                    } else {
                        33
                    }
                }
                4 => self.settings.details_row_pitch_96(),
                6 => 56,
                8 => 48,
                _ => 28,
            })
            .max(1);
        self.item_width = self.px(match self.mode {
            1 => crate::folder_view::icon_item_width(self.size),
            2 => 308,
            3 => self.text_width + 52,
            4 => 598,
            6 => 250,
            _ => 0,
        });
        if self.mode == 3 {
            self.cell = (self.item_width + self.px(10)).max(1);
            self.rows_per_column =
                ((self.content.bottom - self.content.top).max(1) / self.row).max(1) as usize;
            let extent = self.count.div_ceil(self.rows_per_column) as f64 * self.cell as f64;
            if extent > (self.content.right - self.content.left).max(1) as f64 {
                self.content.bottom -= self.px(17);
                self.rows_per_column =
                    ((self.content.bottom - self.content.top).max(1) / self.row).max(1) as usize;
            }
            self.columns = self.count.div_ceil(self.rows_per_column).max(1);
            self.limit = (self.columns as f64 * self.cell as f64
                - (self.content.right - self.content.left).max(1) as f64)
                .max(0.);
        } else {
            // Adding the scrollbar can remove a column. Recompute after that
            // change rather than stretching item rectangles to fill the row.
            for pass in 0..2 {
                let width = (self.content.right - self.content.left).max(1);
                let pitch = match self.mode {
                    1 | 2 => self.item_width + self.px(1),
                    6 => self.px(254),
                    _ => width,
                }
                .max(1);
                self.columns = if matches!(self.mode, 4 | 8) {
                    1
                } else {
                    (width / pitch).max(1) as usize
                };
                self.cell = if self.mode == 1 {
                    width / self.columns as i32
                } else {
                    pitch
                };
                let rows = self.count.div_ceil(self.columns);
                let extent = if self.mode == 1 {
                    self.row_top(rows)
                } else {
                    rows as f64 * self.row as f64
                        + if self.mode == 4 {
                            self.group_starts.len() as f64 * self.group_pitch() as f64
                        } else {
                            0.
                        }
                };
                self.limit =
                    (extent - (self.content.bottom - self.content.top).max(1) as f64).max(0.);
                if pass == 0 && self.limit > 0. {
                    self.content.right -= self.px(17);
                } else {
                    break;
                }
            }
        }
        self.scroll = self.scroll.clamp(0., self.limit);
    }
    fn row_extra(&self) -> [i32; 3] {
        std::array::from_fn(|i| self.px(self.size + 21 + (i as i32 + 1) * 15) - self.row)
    }
    fn lines(&self, index: usize) -> i32 {
        self.snapshot
            .as_ref()
            .map_or(1, |s| s.names.value(index).max(1) as i32)
    }
    fn row_at(&self, y: f64) -> usize {
        if self.mode == 4 && self.grouped {
            return self.index_at_offset(y);
        }
        if self.mode == 1 {
            if let Some(snapshot) = &self.snapshot {
                if snapshot.columns == self.columns {
                    return snapshot
                        .rows
                        .row_at(y.floor() as i64, self.row, self.row_extra());
                }
            }
        }
        (y.max(0.) / self.row.max(1) as f64).floor() as usize
    }
    fn row_top(&self, row: usize) -> f64 {
        if self.mode == 1 {
            if let Some(snapshot) = &self.snapshot {
                if snapshot.columns == self.columns {
                    return snapshot.rows.prefix(row, self.row, self.row_extra()) as f64;
                }
            }
        }
        row as f64 * self.row as f64
    }
    pub fn set_mode(&mut self, mode: i32, size: i32) {
        let viewport_anchor = self.viewport_anchor();
        self.size = size.clamp(16, 256);
        self.mode = if matches!(mode, 1 | 2) {
            if self.size <= 32 {
                2
            } else {
                1
            }
        } else {
            mode
        };
        // Width/font identity, not each wheel stop, decides whether metrics can
        // be reused. A new format is scheduled at the next paint.
        if !self.snapshot_format_matches() {
            self.metrics.cancel();
            if !self.layout_frozen() {
                self.snapshot = None;
                self.text_width = 88;
            }
        }
        self.layout_measured = None;
        self.layout();
        self.restore_anchor(viewport_anchor);
        if let Some(index) = self.cursor {
            self.ensure_visible(index);
        }
    }
    pub fn zoom(&mut self, delta: i32) {
        let next = crate::folder_view::zoom(
            crate::folder_view::Setting {
                mode: self.mode,
                size: self.size,
            },
            delta,
        );
        if (next.mode, next.size) != (self.mode, self.size) {
            self.set_mode(next.mode, next.size);
        }
    }
    pub fn visible(&self) -> &[(usize, RECT)] {
        &self.visible
    }
    pub fn item_rect(&self, index: usize) -> Option<RECT> {
        if index >= self.count {
            return None;
        }
        let (col, row) = if self.mode == 3 {
            (index / self.rows_per_column, index % self.rows_per_column)
        } else {
            (index % self.columns, index / self.columns)
        };
        let relative_top = if self.mode == 4 && self.grouped {
            self.entry_top(index)
        } else {
            self.row_top(row)
        };
        let top = self.content.top
            + (relative_top - if self.mode == 3 { 0. } else { self.scroll }).round() as i32;
        let left = self.content.left
            + (col as f64 * self.cell as f64 - if self.mode == 3 { self.scroll } else { 0. })
                .round() as i32;
        let height = self.px(match self.mode {
            1 => self.size + 20 + (self.lines(index) - 1) * 15,
            2 => {
                self.size
                    + if self.settings.enabled(Key::Compact) {
                        4
                    } else {
                        14
                    }
            }
            3 => {
                if self.settings.enabled(Key::Compact) {
                    20
                } else {
                    32
                }
            }
            4 => {
                if self.settings.enabled(Key::Compact) {
                    // Native UIA bounds overlap the next 21 px row by 1 px.
                    22
                } else {
                    24
                }
            }
            6 => 52,
            8 => 49,
            _ => 24,
        });
        Some(RECT {
            left,
            top,
            right: if self.mode == 8 {
                self.content.right
            } else {
                left + self.item_width
            },
            bottom: top + height,
        })
    }
    pub fn content_bounds(&self) -> RECT {
        self.content
    }
    pub fn horizontal(&self) -> bool {
        self.mode == 3
    }
    pub fn scroll_state(&self) -> (f64, f64) {
        let height = if self.mode == 3 {
            self.content.right - self.content.left
        } else {
            self.content.bottom - self.content.top
        }
        .max(1) as f64;
        (
            if self.limit > 0. {
                self.scroll / self.limit * 100.
            } else {
                0.
            },
            (height / (self.limit + height)).min(1.),
        )
    }
    pub fn scroll_to(&mut self, percent: f64) {
        self.scroll = self.limit * percent.clamp(0., 100.) / 100.;
        self.destination = Some(self.first_index());
        self.reveal = false;
    }
    pub fn content_point(&self, point: POINT) -> POINT {
        let offset = self.scroll.round() as i32;
        POINT {
            x: point.x + if self.horizontal() { offset } else { 0 },
            y: point.y + if self.horizontal() { 0 } else { offset },
        }
    }
    pub fn scroll_gesture(&mut self, point: POINT) -> bool {
        let (position, first, last) = if self.horizontal() {
            (point.x, self.content.left, self.content.right)
        } else {
            (point.y, self.content.top, self.content.bottom)
        };
        let direction = if position < first {
            1
        } else if position >= last {
            -1
        } else {
            0
        };
        self.wheel(direction * 40)
    }
    pub fn viewport_rectangle(&self, start: POINT, end: POINT) -> RECT {
        let offset = self.scroll.round() as i32;
        let x = if self.horizontal() { offset } else { 0 };
        let y = if self.horizontal() { 0 } else { offset };
        RECT {
            left: start.x.min(end.x) - x,
            top: start.y.min(end.y) - y,
            right: start.x.max(end.x) - x,
            bottom: start.y.max(end.y) - y,
        }
    }
    pub fn intersecting(&self, start: POINT, end: POINT) -> BTreeSet<usize> {
        // Restrict work to the rows and columns touched by the rectangle. A
        // small rectangle in a million-item folder never scans that folder.
        let bounds = self.viewport_rectangle(start, end);
        let left = start.x.min(end.x);
        let right = start.x.max(end.x);
        let top = start.y.min(end.y);
        let bottom = start.y.max(end.y);
        if self.count == 0
            || right <= self.content.left
            || bottom <= self.content.top
            || bounds.right <= bounds.left
            || bounds.bottom <= bounds.top
        {
            return BTreeSet::new();
        }
        if self.mode == 4 && self.grouped {
            let from = self.index_at_offset(f64::from(bounds.top - self.content.top));
            let to = self
                .index_at_offset(f64::from(bounds.bottom - 1 - self.content.top))
                .min(self.count.saturating_sub(1));
            return (from..=to)
                .filter(|index| {
                    self.item_rect(*index).is_some_and(|item| {
                        item.right > bounds.left
                            && item.left < bounds.right
                            && item.bottom > bounds.top
                            && item.top < bounds.bottom
                    })
                })
                .collect();
        }
        let from_col = ((left - self.content.left).max(0) / self.cell.max(1)) as usize;
        let to_col = ((right - self.content.left - 1).max(0) / self.cell.max(1)) as usize;
        let row_at = |y: i32| {
            let relative = (y - self.content.top).max(0) as i64;
            if self.mode == 1 {
                self.row_at(relative as f64)
            } else {
                relative as usize / self.row.max(1) as usize
            }
        };
        // Content and Compact Details can overlap the next row. The final exact
        // bounds check also excludes the gaps between icon cells and columns.
        let from_row = row_at(top).saturating_sub(1);
        let to_row = row_at(bottom - 1);
        let mut selected = BTreeSet::new();
        let rows = if self.horizontal() {
            self.rows_per_column
        } else {
            self.count.div_ceil(self.columns)
        };
        for row in from_row..=to_row.min(rows.saturating_sub(1)) {
            for column in from_col..=to_col.min(self.columns - 1) {
                let index = if self.horizontal() {
                    column * self.rows_per_column + row
                } else {
                    row * self.columns + column
                };
                if self.item_rect(index).is_some_and(|item| {
                    item.right > bounds.left
                        && item.left < bounds.right
                        && item.bottom > bounds.top
                        && item.top < bounds.bottom
                }) {
                    selected.insert(index);
                }
            }
        }
        selected
    }
    pub fn pause(&mut self) {
        self.release();
        self.metrics.pause();
    }
    pub fn wheel(&mut self, delta: i32) -> bool {
        let next = (self.scroll
            - delta as f64 / 120. * self.row as f64 * if self.mode == 4 { 3. } else { 1.5 })
        .clamp(0., self.limit);
        if (next - self.scroll).abs() < 0.01 {
            return false;
        }
        self.scroll = next;
        true
    }
    pub fn ensure_visible(&mut self, index: usize) {
        if index >= self.count {
            return;
        }
        self.destination = Some(index);
        self.reveal = true;
        let (top, extent, height) = if self.mode == 3 {
            (
                (index / self.rows_per_column) as f64 * self.cell as f64,
                self.item_width,
                self.content.right - self.content.left,
            )
        } else {
            (
                self.entry_top(index),
                self.item_rect(index).map_or(self.row, |r| r.bottom - r.top),
                self.content.bottom - self.content.top,
            )
        };
        let height = height.max(1) as f64;
        if top < self.scroll {
            self.scroll = top;
        } else if top + extent as f64 > self.scroll + height {
            self.scroll = top + extent as f64 - height;
        }
        self.scroll = self.scroll.clamp(0., self.limit);
    }
    pub fn click(&mut self, index: Option<usize>, ctrl: bool, shift: bool, count: usize) {
        let Some(index) = index.filter(|i| *i < count) else {
            if !ctrl && !shift {
                self.selected.clear();
            }
            return;
        };
        if shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(index);
            if !ctrl {
                self.selected.clear();
            }
            self.selected.extend(anchor.min(index)..=anchor.max(index));
        } else if ctrl {
            if !self.selected.insert(index) {
                self.selected.remove(&index);
            }
            self.anchor = Some(index);
        } else {
            self.selected.clear();
            self.selected.insert(index);
            self.anchor = Some(index);
        }
        self.cursor = Some(index);
    }
    pub fn key(&mut self, key: u16, ctrl: bool, shift: bool, count: usize) -> bool {
        let key = VIRTUAL_KEY(key);
        if ctrl && key == VK_A {
            self.selected = (0..count).collect();
            self.cursor = self.cursor.or((count > 0).then_some(0));
            return true;
        }
        if key == VK_ESCAPE {
            self.selected.clear();
            return true;
        }
        if key == VK_SPACE {
            if let Some(i) = self.cursor {
                self.click(Some(i), ctrl || (self.checkboxes() && !shift), shift, count);
            }
            return true;
        }
        if count == 0 {
            return matches!(
                key,
                VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
            );
        }
        let old = self.cursor.unwrap_or(0);
        let page = if self.mode == 3 {
            ((self.content.right - self.content.left).max(1) / self.cell).max(1) as usize
                * self.rows_per_column
        } else {
            (((self.content.bottom - self.content.top).max(1) / self.row).max(1) as usize)
                * self.columns
        };
        let next = match key {
            VK_UP => old.saturating_sub(if self.mode == 3 { 1 } else { self.columns }),
            VK_DOWN => (old + if self.mode == 3 { 1 } else { self.columns }).min(count - 1),
            VK_LEFT => old.saturating_sub(if self.mode == 3 {
                self.rows_per_column
            } else {
                1
            }),
            VK_RIGHT => (old
                + if self.mode == 3 {
                    self.rows_per_column
                } else {
                    1
                })
            .min(count - 1),
            VK_HOME => 0,
            VK_END => count - 1,
            VK_PRIOR => old.saturating_sub(page),
            VK_NEXT => (old + page).min(count - 1),
            _ => return false,
        };
        if ctrl && !shift {
            self.cursor = Some(next);
        } else {
            self.click(Some(next), false, shift, count);
        }
        self.ensure_visible(next);
        true
    }
    pub fn type_select(&mut self, letter: char, entries: &[Entry]) -> bool {
        if letter.is_control() || entries.is_empty() {
            return false;
        }
        let now = Instant::now();
        if self
            .typed_at
            .is_none_or(|last| now.duration_since(last).as_millis() > 1000)
        {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        let letter = letter.to_lowercase().collect::<String>();
        let cycle = self.typed == letter;
        if !cycle {
            self.typed.push_str(&letter);
        }
        let first = self.cursor.map_or(0, |i| if cycle { i + 1 } else { i });
        let needle = self.typed.as_str();
        let found = (0..entries.len())
            .map(|offset| (first + offset) % entries.len())
            .find(|i| {
                let name = &entries[*i].label;
                if needle.is_ascii() {
                    name.get(..needle.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(needle))
                } else {
                    name.to_lowercase().starts_with(needle)
                }
            });
        if let Some(index) = found {
            self.click(Some(index), false, false, entries.len());
            self.ensure_visible(index);
        }
        true
    }
    pub fn begin_drag(&mut self, p: POINT) -> bool {
        if self.mode == 3 {
            if self.limit <= 0.
                || p.y < self.body.bottom - self.px(17)
                || p.x < self.content.left
                || p.x >= self.content.right
            {
                return false;
            }
            if p.x < self.thumb.left || p.x >= self.thumb.right {
                self.scroll = self.limit
                    * ((p.x - self.content.left) as f64
                        / (self.content.right - self.content.left).max(1) as f64);
            }
            self.dragging = Some((p.x, self.scroll));
            return true;
        }
        if self.limit <= 0.
            || p.x < self.body.right - self.px(12)
            || p.y < self.content.top
            || p.y >= self.content.bottom
        {
            return false;
        }
        if p.y < self.thumb.top || p.y >= self.thumb.bottom {
            self.scroll = self.limit
                * ((p.y - self.content.top) as f64
                    / (self.content.bottom - self.content.top).max(1) as f64);
        }
        self.dragging = Some((p.y, self.scroll));
        true
    }
    pub fn drag(&mut self, p: POINT) -> bool {
        let Some((start, scroll)) = self.dragging else {
            return false;
        };
        if self.mode == 3 {
            let travel =
                (self.content.right - self.content.left - (self.thumb.right - self.thumb.left))
                    .max(1);
            self.scroll =
                (scroll + (p.x - start) as f64 / travel as f64 * self.limit).clamp(0., self.limit);
            return true;
        }
        let travel =
            (self.content.bottom - self.content.top - (self.thumb.bottom - self.thumb.top)).max(1);
        self.scroll =
            (scroll + (p.y - start) as f64 / travel as f64 * self.limit).clamp(0., self.limit);
        true
    }
    pub fn release(&mut self) {
        self.dragging = None;
    }
    pub fn invalidate_layout(&mut self) {
        let anchor = self.viewport_anchor();
        self.generation = self.generation.wrapping_add(1);
        self.metrics.cancel();
        if !self.layout_frozen() {
            self.snapshot = None;
            self.text_width = 88;
            self.layout_measured = None;
            self.layout();
            self.restore_anchor(anchor);
        }
    }
    /// Call before paint with Input::active(). Applying new worker snapshots is
    /// the only path which corrects provisional geometry; that path is frozen
    /// throughout item/rectangle/OLE gestures and scrollbar drags.
    pub fn set_layout_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
    }
    /// OLE pumps window messages after Input::active() becomes false. Bracket
    /// that modal source drag with this additional freeze, then invalidate.
    pub fn set_external_layout_frozen(&mut self, frozen: bool) {
        self.external_frozen = frozen;
    }
    /// Input::active covers captured file gestures. Also defer model mutation
    /// throughout OLE's modal loop and scrollbar capture.
    pub fn model_updates_frozen(&self) -> bool {
        self.external_frozen || self.dragging.is_some()
    }
    fn layout_frozen(&self) -> bool {
        self.frozen || self.external_frozen || self.dragging.is_some()
    }
    /// Before paint, pass Model::loading. Mutable search/enumeration streams use
    /// bounded owned visible-name packets rather than forcing Arc::make_mut to
    /// clone an entire growing model on its next append.
    pub fn set_model_loading(&mut self, loading: bool) {
        self.loading = loading;
    }
    /// (measured names, total names, final geometry, measurement failure).
    pub fn geometry_status(&self) -> (usize, usize, bool, bool) {
        if !matches!(self.mode, 1 | 3) {
            return (self.count, self.count, true, false);
        }
        self.snapshot
            .as_ref()
            .map_or((0, self.count, false, false), |s| {
                let current = s.ticket == self.ticket
                    && s.names.len == self.count
                    && self.snapshot_format_matches();
                (
                    s.names.known(),
                    self.count,
                    current && s.complete && (self.mode == 3 || s.columns == self.columns),
                    current && s.failed,
                )
            })
    }
    /// Font/settings broadcasts can invalidate the exact same font used for
    /// painting and measuring; DPI changes are detected by paint automatically.
    pub fn invalidate_fonts(&mut self) {
        self.fonts = None;
        self.invalidate_layout();
    }
    fn format(&self) -> Option<geometry::Format> {
        if !matches!(self.mode, 1 | 3) {
            return None;
        }
        Some(geometry::Format {
            font: self.fonts.as_ref()?.metric.clone(),
            dpi: self.px(96),
            scale: self.scale.to_bits(),
            width: if self.mode == 1 {
                self.px(crate::folder_view::icon_item_width(self.size) - 14)
                    .max(1)
            } else {
                0
            },
        })
    }
    fn snapshot_format_matches(&self) -> bool {
        self.format()
            .as_ref()
            .is_some_and(|f| self.metrics.matches(f))
    }
    fn first_index(&self) -> usize {
        if self.mode == 3 {
            (self.scroll / self.cell.max(1) as f64).floor() as usize * self.rows_per_column
        } else {
            self.row_at(self.scroll) * self.columns
        }
    }
    fn viewport_anchor(&self) -> Option<(usize, f64)> {
        let index = self.first_index().min(self.count.checked_sub(1)?);
        let position = if self.mode == 3 {
            (index / self.rows_per_column) as f64 * self.cell as f64
        } else {
            self.entry_top(index)
        };
        Some((index, position - self.scroll))
    }
    fn restore_anchor(&mut self, anchor: Option<(usize, f64)>) {
        if let Some((index, offset)) = anchor {
            let position = if self.mode == 3 {
                (index / self.rows_per_column) as f64 * self.cell as f64
            } else {
                self.entry_top(index)
            };
            self.scroll = (position - offset).clamp(0., self.limit);
        }
    }
    fn measure(&mut self, entries: &Arc<Vec<Entry>>) {
        let Some(format) = self.format() else {
            self.metrics.pause();
            return;
        };
        let first = self.first_index().min(self.count);
        let visible = if self.mode == 3 {
            ((self.content.right - self.content.left).max(1) / self.cell.max(1) + 2) as usize
                * self.rows_per_column
        } else {
            ((self.content.bottom - self.content.top).max(1) / self.row.max(1) + 2) as usize
                * self.columns
        };
        let per_line = if self.mode == 3 {
            self.rows_per_column
        } else {
            self.columns
        };
        let mut priority =
            vec![first.saturating_sub(per_line)..first.saturating_add(visible + per_line)];
        if let Some(index) = self.destination {
            let start = index / per_line * per_line;
            priority.insert(0, start..start.saturating_add(per_line));
        }
        let (ticket, changed) = if self.loading {
            self.metrics
                .request_streaming(entries, self.generation, format, self.columns, priority)
        } else {
            self.metrics
                .request(entries, self.generation, format, self.columns, priority)
        };
        self.ticket = ticket;
        if self.layout_frozen() {
            return;
        }
        let anchor = self.viewport_anchor();
        if changed || self.snapshot.as_ref().is_some_and(|s| s.ticket != ticket) {
            self.snapshot = None;
            self.text_width = 88;
            self.layout_measured = None;
        }
        if let Some(snapshot) = self.metrics.take(ticket) {
            self.text_width = if self.mode == 3 {
                snapshot.names.max().max(4) as i32
            } else {
                88
            };
            self.snapshot = Some(snapshot);
            self.layout_measured = None;
        }
        if self.layout_measured.is_none() {
            self.layout();
            self.restore_anchor(anchor);
        }
        if let Some(index) = self.destination {
            let start = index / per_line * per_line;
            if self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.names.resolved(start..(start + per_line).min(self.count)))
            {
                if self.reveal {
                    self.ensure_visible(index);
                }
                self.destination = None;
                self.reveal = false;
            }
        }
        if self.mode == 1
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.columns != self.columns)
        {
            // A newly discovered scrollbar may change the column grouping.
            // Schedule that grouping now, even if this was the final batch.
            let format = self.format().unwrap();
            self.ticket = if self.loading {
                self.metrics
                    .request_streaming(
                        entries,
                        self.generation,
                        format,
                        self.columns,
                        vec![first..first.saturating_add(visible)],
                    )
                    .0
            } else {
                self.metrics
                    .request(
                        entries,
                        self.generation,
                        format,
                        self.columns,
                        vec![first..first.saturating_add(visible)],
                    )
                    .0
            };
        }
    }
    pub unsafe fn paint(
        &mut self,
        dc: HDC,
        body: RECT,
        entries: &Arc<Vec<Entry>>,
        scale: f32,
        dark: bool,
        accent: u32,
        mouse: POINT,
        focused: bool,
    ) -> Vec<(RECT, String)> {
        self.body = body;
        self.scale = scale;
        let identity = Arc::as_ptr(entries) as usize;
        let groups_changed = self.groups_identity != (entries.as_ptr() as usize, entries.len());
        self.update_groups(entries);
        if self.count != entries.len() || self.entries_identity != identity {
            self.entries_identity = identity;
            self.count = entries.len();
            self.selected.retain(|i| *i < self.count);
        }
        if groups_changed {
            self.layout_measured = None;
        }
        let bg = if dark { 0x191919 } else { 0xffffff };
        let fg = if dark { 0xe8e8e8 } else { 0x191919 };
        let muted = if dark { 0xb6b6b6 } else { 0x666666 };
        crate::paint::fill(dc, body, bg, 0);
        let dpi = self.px(100);
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            let mut shell_font = LOGFONTW::default();
            let font = if windows::Win32::UI::HiDpi::SystemParametersInfoForDpi(
                windows::Win32::UI::WindowsAndMessaging::SPI_GETICONTITLELOGFONT.0,
                std::mem::size_of::<LOGFONTW>() as u32,
                Some((&mut shell_font as *mut LOGFONTW).cast()),
                0,
                self.px(96).max(1) as u32,
            )
            .is_ok()
            {
                CreateFontIndirectW(&shell_font)
            } else {
                crate::paint::font(self.px(12), false, false)
            };
            self.fonts = Some(Fonts {
                main: font,
                small: crate::paint::font(self.px(11), false, false),
                dpi,
                metric: geometry::Font::from_handle(font),
            });
        }
        let old_font = SelectObject(dc, self.fonts.as_ref().unwrap().main.into());
        SetBkMode(dc, TRANSPARENT);
        self.layout();
        self.measure(entries);
        let mut hits = vec![(body, "file:background".into())];
        if self.mode == 4 {
            let detail_rects = self.detail_rects();
            for (visible_index, (index, column, mut rect)) in
                detail_rects.iter().copied().enumerate()
            {
                rect.bottom = body.top + self.px(25);
                if inside(rect, mouse) {
                    crate::paint::fill(dc, rect, if dark { 0x292929 } else { 0xf2f2f2 }, 0);
                }
                draw_text(
                    dc,
                    inset(rect, self.px(12), 0),
                    column.label(),
                    muted,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                hits.push((rect, format!("file:sort:{}", column as u8)));
                if visible_index + 1 < detail_rects.len() {
                    hits.push((
                        RECT {
                            left: rect.right - self.px(4),
                            right: rect.right + self.px(4),
                            ..rect
                        },
                        format!("file:resize:{index}"),
                    ));
                }
            }
            crate::paint::fill(
                dc,
                RECT {
                    top: self.content.top - 1,
                    bottom: self.content.top,
                    ..self.content
                },
                if dark { 0x292929 } else { 0xe5e5e5 },
                0,
            );
            if self.grouped {
                for (start, label) in &self.group_starts {
                    let top = self.content.top
                        + (self.entry_top(*start) - self.scroll).round() as i32
                        - self.group_pitch();
                    let rect = RECT {
                        left: self.content.left,
                        top,
                        right: self.content.right,
                        bottom: top + self.group_pitch(),
                    };
                    if rect.bottom <= self.content.top || rect.top >= self.content.bottom {
                        continue;
                    }
                    crate::paint::fill(dc, rect, if dark { 0x222222 } else { 0xf7f7f7 }, 0);
                    draw_text(
                        dc,
                        inset(rect, self.px(12), 0),
                        label,
                        muted,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                }
            }
        }
        self.visible.clear();
        let horizontal = self.mode == 3;
        let pitch = if horizontal { self.cell } else { self.row };
        let per_line = if horizontal {
            self.rows_per_column
        } else {
            self.columns
        };
        let extent = if horizontal {
            self.content.right - self.content.left
        } else {
            self.content.bottom - self.content.top
        };
        let first_row = if self.mode == 1 {
            self.row_at(self.scroll)
        } else if self.mode == 4 && self.grouped {
            self.index_at_offset(self.scroll)
        } else {
            (self.scroll / pitch as f64).floor() as usize
        };
        let rows = (extent.max(1) as usize).div_ceil(pitch as usize) + 1;
        let start = if self.mode == 4 && self.grouped {
            first_row.saturating_sub(1)
        } else {
            first_row * per_line
        };
        let end = if self.mode == 4 && self.grouped {
            (first_row + rows + self.group_starts.len() + 2).min(entries.len())
        } else {
            ((first_row + rows) * per_line).min(entries.len())
        };
        for index in start.min(entries.len())..end {
            let rect = self.item_rect(index).unwrap();
            if rect.bottom > self.content.top
                && rect.top < self.content.bottom
                && rect.right > self.content.left
                && rect.left < self.content.right
            {
                self.visible.push((index, rect));
            }
        }
        let edge = self
            .px(if matches!(self.mode, 1 | 2) {
                self.size
            } else if self.mode == 6 {
                48
            } else if self.mode == 8 {
                32
            } else {
                16
            })
            .max(8);
        self.media.set_view(self.mode, self.scale);
        self.media.prepare(entries, &self.visible, edge);
        let source = CreateCompatibleDC(Some(dc));
        let saved = SaveDC(dc);
        IntersectClipRect(
            dc,
            self.content.left,
            self.content.top,
            self.content.right,
            self.content.bottom,
        );
        for (index, rect) in &self.visible {
            let entry = &entries[*index];
            let rect = *rect;
            let selected = self.selected.contains(index);
            if selected || inside(rect, mouse) {
                crate::paint::fill(
                    dc,
                    inset(rect, self.px(2), self.px(1)),
                    if selected {
                        if dark {
                            0x4a3930
                        } else {
                            0xfbe6d8
                        }
                    } else if dark {
                        0x303030
                    } else {
                        0xf2f2f2
                    },
                    self.px(4),
                );
            }
            let icon = if self.mode == 1 {
                RECT {
                    left: rect.left + (rect.right - rect.left - edge) / 2,
                    top: rect.top,
                    right: rect.left + (rect.right - rect.left + edge) / 2,
                    bottom: rect.top + edge,
                }
            } else {
                let offset = self.px(match self.mode {
                    2 | 3 => 32,
                    4 | 6 => 4 + self.settings.checkbox_gutter_96(),
                    8 => 34,
                    _ => 4,
                });
                let top = if self.settings.enabled(Key::Compact) && matches!(self.mode, 2 | 3 | 4) {
                    rect.top + (rect.bottom - rect.top - edge) / 2
                } else {
                    rect.top
                        + self.px(if self.mode == 4 {
                            3
                        } else if self.mode == 6 {
                            2
                        } else {
                            7
                        })
                };
                RECT {
                    left: rect.left + offset,
                    top,
                    right: rect.left + offset + edge,
                    bottom: top + edge,
                }
            };
            if !self.media.draw(dc, source, entry, edge, icon) {
                // A cheap geometry placeholder is replaced by the actual system
                // icon/thumbnail as soon as the background STA returns it.
                crate::paint::fill(
                    dc,
                    inset(icon, edge / 6, edge / 6),
                    if entry.is_dir {
                        0x4eb6e8
                    } else {
                        if dark {
                            0x777777
                        } else {
                            0xbbbbbb
                        }
                    },
                    self.px(2),
                );
            }
            if self.mode == 1 {
                draw_text(
                    dc,
                    RECT {
                        left: rect.left + self.px(7),
                        top: icon.bottom + self.px(2),
                        right: rect.right - self.px(7),
                        bottom: rect.bottom - self.px(2),
                    },
                    &entry.label,
                    fg,
                    DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL,
                );
            } else {
                let detail_rects = (self.mode == 4).then(|| self.detail_rects());
                let name_rect = detail_rects.as_ref().and_then(|rects| {
                    rects
                        .iter()
                        .find(|(_, column, _)| *column == crate::folder_view::Column::Name)
                        .map(|(_, _, rect)| *rect)
                });
                let name_right = name_rect.map_or(rect.right, |r| r.right);
                draw_text(
                    dc,
                    RECT {
                        left: icon.right
                            + self.px(if matches!(self.mode, 2 | 3) {
                                0
                            } else if self.mode == 6 {
                                3
                            } else {
                                2
                            }),
                        top: rect.top + self.px(if self.mode == 6 { 5 } else { 0 }),
                        right: name_right - self.px(8),
                        bottom: if matches!(self.mode, 6 | 8) {
                            rect.top + self.px(if self.mode == 6 { 20 } else { 25 })
                        } else {
                            rect.bottom
                        },
                    },
                    &entry.label,
                    fg,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                if self.mode == 4 {
                    for (_, column, header) in detail_rects.unwrap_or_default() {
                        let value = match column {
                            crate::folder_view::Column::Name => continue,
                            crate::folder_view::Column::DateModified => date(entry.modified),
                            crate::folder_view::Column::DateCreated => date(entry.created),
                            crate::folder_view::Column::Type => kind(entry),
                            crate::folder_view::Column::Size => {
                                if entry.is_dir {
                                    String::new()
                                } else {
                                    bytes(entry.size)
                                }
                            }
                            crate::folder_view::Column::Status => entry.metadata.status.clone(),
                            crate::folder_view::Column::Tags => entry.metadata.tags.clone(),
                            crate::folder_view::Column::TrackNumber => {
                                entry.metadata.track_number.clone()
                            }
                            crate::folder_view::Column::Title => entry.metadata.title.clone(),
                            crate::folder_view::Column::Artists => entry.metadata.artists.clone(),
                            crate::folder_view::Column::Album => entry.metadata.album.clone(),
                            crate::folder_view::Column::Length => entry.metadata.length.clone(),
                            crate::folder_view::Column::Authors => entry.metadata.authors.clone(),
                            crate::folder_view::Column::Categories => {
                                entry.metadata.categories.clone()
                            }
                        };
                        if !value.is_empty() {
                            draw_text(
                                dc,
                                inset(
                                    RECT {
                                        top: rect.top,
                                        bottom: rect.bottom,
                                        ..header
                                    },
                                    self.px(12),
                                    0,
                                ),
                                &value,
                                muted,
                                if column == crate::folder_view::Column::Size {
                                    DT_RIGHT
                                } else {
                                    DT_LEFT
                                } | DT_SINGLELINE
                                    | DT_VCENTER
                                    | DT_END_ELLIPSIS,
                            );
                        }
                    }
                } else if matches!(self.mode, 6 | 8) {
                    draw_text(
                        dc,
                        RECT {
                            left: icon.right + self.px(8),
                            top: rect.top + self.px(23),
                            right: rect.right - self.px(8),
                            bottom: rect.bottom,
                        },
                        &format!(
                            "{}\n{}",
                            kind(entry),
                            if entry.is_dir {
                                String::new()
                            } else {
                                bytes(entry.size)
                            }
                        ),
                        muted,
                        DT_END_ELLIPSIS,
                    );
                }
            }
            if focused && self.cursor == Some(*index) {
                DrawFocusRect(dc, &inset(rect, self.px(3), self.px(2)));
            }
            if let Some(check) = self.checkbox_rect(*index) {
                crate::paint::fill(dc, check, if dark { 0x303030 } else { 0xffffff }, 0);
                let brush = CreateSolidBrush(COLORREF(if selected { accent } else { muted }));
                FrameRect(dc, &check, brush);
                DeleteObject(brush.into());
                if selected {
                    let pen = CreatePen(PS_SOLID, self.px(2).max(1), COLORREF(fg));
                    let old = SelectObject(dc, pen.into());
                    MoveToEx(dc, check.left + self.px(3), check.top + self.px(8), None);
                    LineTo(dc, check.left + self.px(7), check.top + self.px(12));
                    LineTo(dc, check.left + self.px(13), check.top + self.px(4));
                    SelectObject(dc, old);
                    DeleteObject(pen.into());
                }
            }
            hits.push((rect, format!("file:item:{index}")));
        }
        RestoreDC(dc, saved);
        DeleteDC(source);
        if self.limit > 0. {
            let height = if horizontal {
                self.content.right - self.content.left
            } else {
                self.content.bottom - self.content.top
            };
            let thumb_height = ((height as f64 * self.scroll_state().1) as i32)
                .max(self.px(28))
                .min(height);
            let top = self.content.top
                + ((height - thumb_height) as f64 * self.scroll / self.limit).round() as i32;
            self.thumb = if horizontal {
                let left = self.content.left + top - self.content.top;
                RECT {
                    left,
                    top: body.bottom - self.px(8),
                    right: left + thumb_height,
                    bottom: body.bottom - self.px(3),
                }
            } else {
                RECT {
                    left: body.right - self.px(8),
                    top,
                    right: body.right - self.px(3),
                    bottom: top + thumb_height,
                }
            };
            crate::paint::fill(
                dc,
                self.thumb,
                if dark { 0x777777 } else { 0x888888 },
                self.px(4),
            );
        }
        SelectObject(dc, old_font);
        hits
    }
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn inset(r: RECT, x: i32, y: i32) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right - x,
        bottom: r.bottom - y,
    }
}
unsafe fn draw_text(dc: HDC, mut rect: RECT, value: &str, color: u32, flags: DRAW_TEXT_FORMAT) {
    if rect.right <= rect.left || rect.bottom <= rect.top || !RectVisible(dc, &rect).as_bool() {
        return;
    }
    SetTextColor(dc, COLORREF(color));
    DrawTextW(
        dc,
        &mut value.encode_utf16().collect::<Vec<_>>(),
        &mut rect,
        flags | DT_NOPREFIX,
    );
}
pub(crate) fn kind(e: &Entry) -> String {
    if e.is_dir {
        "Папка с файлами".into()
    } else {
        e.path
            .extension()
            .map(|s| format!("Файл {}", s.to_string_lossy().to_uppercase()))
            .unwrap_or_else(|| "Файл".into())
    }
}
pub(crate) fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} Б")
    } else if n < 1024 * 1024 {
        format!("{} КБ", n.div_ceil(1024))
    } else {
        format!("{:.1} МБ", n as f64 / 1048576.)
    }
}
fn date(value: u64) -> String {
    unsafe {
        let mut time = SYSTEMTIME::default();
        let file = FILETIME {
            dwLowDateTime: value as u32,
            dwHighDateTime: (value >> 32) as u32,
        };
        let mut local = FILETIME::default();
        if windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&file, &mut local).is_err()
            || FileTimeToSystemTime(&local, &mut time).is_err()
        {
            return String::new();
        }
        format!(
            "{:02}.{:02}.{} {:02}:{:02}",
            time.wDay, time.wMonth, time.wYear, time.wHour, time.wMinute
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn install_lines(page: &mut Page, lines: &[u8]) {
        let mut names = geometry::Index::default();
        names.len = lines.len();
        for (index, &value) in lines.iter().enumerate() {
            names.set(index, u32::from(value));
        }
        let mut rows = geometry::Index::default();
        rows.len = lines.len().div_ceil(page.columns);
        for row in 0..rows.len {
            rows.set(
                row,
                names
                    .range_max(row * page.columns..((row + 1) * page.columns).min(lines.len()))
                    .max(1),
            );
        }
        page.snapshot = Some(Arc::new(geometry::Snapshot {
            ticket: 0,
            names,
            rows,
            columns: page.columns,
            complete: true,
            failed: false,
        }));
        page.layout_measured = None;
    }
    #[test]
    fn modified_date_groups_add_headers_without_changing_item_indices() {
        let entry = |name: &str, modified| Entry {
            path: std::path::PathBuf::from(format!(r"C:\Downloads\{name}")),
            name: name.to_owned(),
            label: name.to_owned(),
            is_dir: false,
            attributes: 0,
            size: 1,
            modified,
            created: 0,
            metadata: Default::default(),
        };
        let entries = vec![
            entry("old-a.txt", 132_537_600_000_000_000),
            entry("old-b.txt", 132_537_600_000_000_000),
            entry("unknown.txt", 0),
        ];
        let mut page = Page::default();
        page.body = RECT {
            right: 1000,
            bottom: 600,
            ..Default::default()
        };
        page.count = entries.len();
        page.set_mode(4, 16);
        page.set_grouped(true);
        page.update_groups(&entries);
        page.layout();

        assert_eq!(page.group_starts.len(), 2);
        let first = page.item_rect(0).unwrap();
        let second = page.item_rect(1).unwrap();
        let third = page.item_rect(2).unwrap();
        assert_eq!(first.top, page.content.top + page.group_pitch());
        assert_eq!(second.top, first.top + page.row);
        assert_eq!(third.top, second.top + page.row + page.group_pitch());
        assert_eq!(page.index_at_offset(0.), 0);
        assert_eq!(
            page.index_at_offset(page.entry_top(0) + f64::from(page.row)),
            1
        );
        assert_eq!(page.index_at_offset(page.entry_top(2)), 2);
        assert_eq!(page.item_rect(0).map(|_| 0), Some(0));
    }
    #[test]
    fn compact_rows_fit_icons_and_checkboxes_and_restore_standard_geometry() {
        for scale in [1., 1.25, 1.5, 2.] {
            let mut page = Page::default();
            page.scale = scale;
            page.body = RECT {
                right: 1200,
                bottom: 900,
                ..Default::default()
            };
            page.count = 100;
            let mut settings = Settings::default();
            for (mode, size, standard_pitch, standard_height, compact_pitch, compact_height) in [
                (4, 16, 28, 24, 21, 22),
                (3, 16, 33, 32, 21, 20),
                (2, 16, 31, 30, 21, 20),
                (2, 32, 47, 46, 37, 36),
                (1, 96, 117, 116, 117, 116),
                (6, 48, 56, 52, 56, 52),
                (8, 32, 48, 49, 48, 49),
            ] {
                settings.set(Key::Compact, 0);
                settings.set(Key::ItemCheckboxes, 0);
                page.set_settings(settings);
                page.set_mode(mode, size);
                let original = page.item_rect(0).unwrap();
                assert_eq!(page.row, page.px(standard_pitch));
                assert_eq!(original.bottom - original.top, page.px(standard_height));
                settings.set(Key::Compact, 1);
                settings.set(Key::ItemCheckboxes, 1);
                page.set_settings(settings);
                assert_eq!(page.row, page.px(compact_pitch));
                let item = page.item_rect(0).unwrap();
                assert_eq!(item.bottom - item.top, page.px(compact_height));
                let check = page.checkbox_rect(0).unwrap();
                assert!(check.left >= item.left && check.top >= item.top);
                assert!(check.right <= item.right && check.bottom <= item.bottom);
                if mode != 1 {
                    assert!(check.right < page.label_rect(0).unwrap().left);
                }
                if mode == 4 {
                    let second = page.item_rect(1).unwrap();
                    assert!(item.bottom > second.top);
                    assert_eq!(
                        page.intersecting(
                            POINT {
                                x: item.left + 100,
                                y: second.top
                            },
                            POINT {
                                x: item.left + 110,
                                y: item.bottom
                            },
                        ),
                        BTreeSet::from([0, 1]),
                        "the shared Compact edge must retain both native item bounds"
                    );
                }
                settings.set(Key::Compact, 0);
                settings.set(Key::ItemCheckboxes, 0);
                page.set_settings(settings);
                assert_eq!(page.item_rect(0), Some(original));
            }
        }
    }
    #[test]
    fn checkbox_gestures_toggle_ranges_cancel_without_dragging_and_keep_body_drags() {
        use super::super::input::{Input, Movement};
        let mut page = Page::default();
        page.body = RECT {
            right: 1000,
            bottom: 700,
            ..Default::default()
        };
        page.count = 100;
        let mut settings = Settings::default();
        settings.set(Key::ItemCheckboxes, 1);
        settings.set(Key::Compact, 1);
        page.set_settings(settings);
        let center = |rect: RECT| POINT {
            x: (rect.left + rect.right) / 2,
            y: (rect.top + rect.bottom) / 2,
        };
        let mut input = Input::default();
        page.click(Some(2), false, false, 100);
        let p = center(page.checkbox_rect(5).unwrap());
        input.press(&mut page, p, Some(5), false, false, 100);
        assert_eq!(page.selected, BTreeSet::from([2]));
        input.finish_at(&mut page, p, 100);
        assert_eq!(page.selected, BTreeSet::from([2, 5]));
        input.press(&mut page, p, Some(5), true, false, 100);
        input.finish_at(&mut page, p, 100);
        assert_eq!(page.selected, BTreeSet::from([2]));
        let q = center(page.checkbox_rect(8).unwrap());
        input.press(&mut page, q, Some(8), false, true, 100);
        input.finish_at(&mut page, q, 100);
        assert_eq!(page.selected, BTreeSet::from([5, 6, 7, 8]));
        input.press(&mut page, p, Some(5), false, false, 100);
        assert!(matches!(
            input.move_to(&mut page, POINT { x: p.x + 8, ..p }, (4, 4), 100),
            Movement::Idle
        ));
        assert!(input.active());
        input.finish_at(&mut page, p, 100);
        assert_eq!(page.selected, BTreeSet::from([5, 6, 7, 8]));
        input.press(&mut page, p, Some(5), false, false, 100);
        input.cancel();
        assert!(!input.finish(&mut page, 100));
        input.press(&mut page, p, Some(5), false, false, 100);
        input.finish_at(&mut page, POINT { x: p.x + 100, ..p }, 100);
        assert_eq!(page.selected, BTreeSet::from([5, 6, 7, 8]));
        let body = center(page.item_rect(5).unwrap());
        input.press(&mut page, body, Some(5), false, false, 100);
        assert_eq!(page.selected.len(), 4);
        assert!(matches!(
            input.move_to(
                &mut page,
                POINT {
                    x: body.x + 8,
                    ..body
                },
                (4, 4),
                100
            ),
            Movement::Transfer { right: false }
        ));
        assert_eq!(page.selected.len(), 4);
        page.cursor = Some(5);
        page.key(VK_SPACE.0, false, false, 100);
        assert_eq!(page.selected, BTreeSet::from([6, 7, 8]));
        page.key(VK_SPACE.0, false, false, 100);
        assert_eq!(page.selected, BTreeSet::from([5, 6, 7, 8]));
    }
    #[test]
    fn changing_density_preserves_the_first_visible_item_and_selected_paths() {
        let mut page = Page::default();
        page.body = RECT {
            right: 1000,
            bottom: 700,
            ..Default::default()
        };
        page.count = 1000;
        page.layout();
        page.click(Some(20), false, false, 1000);
        page.wheel(-480);
        let index = (page.scroll / f64::from(page.row)).floor() as usize;
        let before = page.item_rect(index).unwrap();
        page.visible.push((index, before));
        let mut settings = Settings::default();
        settings.set(Key::Compact, 1);
        page.set_settings(settings);
        assert_eq!(page.item_rect(index).unwrap().top, before.top);
        assert_eq!(page.selected, BTreeSet::from([20]));
        assert_eq!(page.cursor, Some(20));
    }
    #[test]
    fn explorer_selection_bounds_are_independent_of_the_grid_pitch() {
        let mut page = Page::default();
        page.body = RECT {
            left: 205,
            top: 136,
            right: 1108,
            bottom: 708,
        };
        page.count = 51;
        for (size, width, height, pitch) in
            [(48, 74, 68, 80), (96, 105, 116, 109), (256, 271, 276, 290)]
        {
            page.set_mode(1, size);
            let mut lines = vec![1; page.count];
            if size == 48 {
                lines[3..].fill(2);
            }
            install_lines(&mut page, &lines);
            page.layout();
            let first = page.item_rect(0).unwrap();
            let second = page.item_rect(1).unwrap();
            assert_eq!(
                (
                    first.left,
                    first.top,
                    first.right - first.left,
                    first.bottom - first.top
                ),
                (219, 142, width, height)
            );
            assert_eq!(second.left - first.left, pitch);
        }
        page.set_mode(3, 16);
        page.text_width = 88;
        page.layout();
        assert_eq!(page.rows_per_column, 17);
        assert_eq!(page.item_rect(1).unwrap().top, 175);
        assert_eq!(page.item_rect(17).unwrap().left, 369);
        page.key(VK_RIGHT.0, false, false, 51);
        assert_eq!(page.cursor, Some(17));
    }
    #[test]
    fn explorer_wrapped_names_size_each_row_without_changing_short_item_bounds() {
        let mut page = Page::default();
        page.body = RECT {
            left: 205,
            top: 136,
            right: 1108,
            bottom: 708,
        };
        page.count = 51;
        page.set_mode(1, 256);
        let mut lines = vec![2; 51];
        lines[..3].fill(1);
        install_lines(&mut page, &lines);
        page.layout();
        assert_eq!(page.item_rect(0).unwrap().bottom, 418);
        assert_eq!(page.item_rect(3).unwrap().top, 419);
        assert_eq!(page.item_rect(6).unwrap().top, 711);
        assert_eq!(page.item_rect(3).unwrap().bottom, 710);
        page.ensure_visible(50);
        assert!(page.item_rect(50).unwrap().bottom <= page.content.bottom);
        page.scroll_to(100.);
        assert!(page.item_rect(50).unwrap().bottom <= page.content.bottom);
    }
    #[test]
    fn shell_label_worker_wraps_unspaced_filenames_and_reuses_effective_width() {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let font = crate::paint::font(12, false, false);
            let old = SelectObject(dc, font.into());
            let entries: Arc<Vec<_>> = Arc::new(
                ["A00", "A01", "B00.png", "Document00.txt"]
                    .into_iter()
                    .map(|name| Entry {
                        path: name.into(),
                        name: name.into(),
                        label: name.into(),
                        is_dir: false,
                        attributes: 0,
                        size: 0,
                        modified: 0,
                        created: 0,
                        metadata: Default::default(),
                    })
                    .collect(),
            );
            let mut page = Page::default();
            page.count = entries.len();
            page.fonts = Some(Fonts {
                main: font,
                small: crate::paint::font(11, false, false),
                dpi: 100,
                metric: geometry::Font::from_handle(font),
            });
            page.set_mode(1, 48);
            let settle = |page: &mut Page| {
                let start = Instant::now();
                loop {
                    page.measure(&entries);
                    if page.geometry_status().2 {
                        break;
                    }
                    assert!(start.elapsed() < std::time::Duration::from_secs(5));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            };
            settle(&mut page);
            assert_eq!(
                (0..4).map(|i| page.lines(i)).collect::<Vec<_>>(),
                [1, 1, 1, 2]
            );
            let ticket = page.ticket;
            page.set_mode(1, 50);
            settle(&mut page);
            assert_eq!(page.ticket, ticket);
            page.set_mode(1, 96);
            settle(&mut page);
            assert_eq!(
                (0..4).map(|i| page.lines(i)).collect::<Vec<_>>(),
                [1, 1, 1, 1]
            );
            page.set_mode(3, 16);
            settle(&mut page);
            assert_eq!(page.text_width, 88);
            SelectObject(dc, old);
            DeleteDC(dc);
        }
    }
    #[test]
    fn rectangle_selection_handles_scrolling_and_modifier_combinations() {
        use super::super::input::{Input, Movement};
        let mut page = Page::default();
        page.body = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        page.count = 1_000_000;
        page.layout();
        let mut gesture = Input::default();
        let start = POINT { x: 20, y: 31 };
        let end = POINT { x: 90, y: 100 };
        gesture.press(&mut page, start, None, false, false, 1_000_000);
        assert!(matches!(
            gesture.move_to(&mut page, end, (4, 4), 1_000_000),
            Movement::Changed
        ));
        assert_eq!(page.selected, BTreeSet::from([0, 1, 2]));
        gesture.finish(&mut page, 1_000_000);
        page.click(Some(5), true, false, 1_000_000);
        gesture.press(&mut page, start, None, true, false, 1_000_000);
        gesture.move_to(&mut page, end, (4, 4), 1_000_000);
        assert_eq!(page.selected, BTreeSet::from([5]));
        gesture.finish(&mut page, 1_000_000);
        gesture.press(&mut page, start, None, false, true, 1_000_000);
        gesture.move_to(&mut page, end, (4, 4), 1_000_000);
        assert_eq!(page.selected, BTreeSet::from([0, 1, 2, 5]));
        gesture.finish(&mut page, 1_000_000);
        page.scroll = 280.;
        let start = page.content_point(start);
        let end = page.content_point(end);
        assert_eq!(page.intersecting(start, end), BTreeSet::from([10, 11, 12]));
    }
    #[test]
    fn clicking_a_selected_file_keeps_the_group_until_drag_or_release() {
        use super::super::input::{Input, Movement};
        let mut page = Page::default();
        page.selected = BTreeSet::from([2, 5, 8]);
        let mut gesture = Input::default();
        let point = POINT { x: 40, y: 60 };
        gesture.press(&mut page, point, Some(5), false, false, 100);
        assert_eq!(page.selected.len(), 3);
        assert!(matches!(
            gesture.move_to(&mut page, POINT { x: 41, y: 61 }, (4, 4), 100),
            Movement::Idle
        ));
        assert!(matches!(
            gesture.move_to(&mut page, POINT { x: 70, y: 80 }, (4, 4), 100),
            Movement::Transfer { right: false }
        ));
        assert_eq!(page.selected, BTreeSet::from([2, 5, 8]));
        assert!(!gesture.finish(&mut page, 100));
        gesture.press(&mut page, point, Some(5), false, false, 100);
        gesture.finish(&mut page, 100);
        assert_eq!(page.selected, BTreeSet::from([5]));
    }
    #[test]
    fn right_click_and_right_drag_keep_the_selected_group() {
        use super::super::input::{Input, Movement};
        let mut page = Page::default();
        page.selected = BTreeSet::from([2, 5, 8]);
        let mut gesture = Input::default();
        let start = POINT { x: 40, y: 60 };
        gesture.press_right(&mut page, start, 5, 100);
        assert!(matches!(
            gesture.move_to(&mut page, POINT { x: 42, y: 61 }, (4, 4), 100),
            Movement::Idle
        ));
        assert!(gesture.finish(&mut page, 100));
        assert_eq!(page.selected, BTreeSet::from([2, 5, 8]));

        gesture.press_right(&mut page, start, 5, 100);
        assert!(matches!(
            gesture.move_to(&mut page, POINT { x: 70, y: 80 }, (4, 4), 100),
            Movement::Transfer { right: true }
        ));
        assert_eq!(page.selected, BTreeSet::from([2, 5, 8]));
        assert!(!gesture.finish(&mut page, 100));

        gesture.press_right(&mut page, start, 9, 100);
        assert_eq!(page.selected, BTreeSet::from([9]));
        gesture.cancel();
        assert!(!gesture.finish(&mut page, 100));
        assert_eq!(page.selected, BTreeSet::from([9]));
    }
    #[test]
    fn list_rectangles_follow_horizontal_scroll_and_exclude_column_gaps() {
        let mut page = Page::default();
        page.body = RECT {
            right: 1000,
            bottom: 240,
            ..Default::default()
        };
        page.count = 1_000_000;
        page.set_mode(3, 16);
        page.scroll = f64::from(page.cell * 100);
        let index = page.rows_per_column * 100 + 2;
        let item = page.item_rect(index).unwrap();
        assert_eq!(item.left, page.content.left);
        let start = page.content_point(POINT {
            x: item.left + 2,
            y: item.top + 2,
        });
        let end = page.content_point(POINT {
            x: item.left + 12,
            y: item.top + 12,
        });
        assert_eq!(page.intersecting(start, end), BTreeSet::from([index]));
        let start = page.content_point(POINT {
            x: item.right + 1,
            y: item.top + 2,
        });
        let end = page.content_point(POINT {
            x: item.right + 5,
            y: item.top + 12,
        });
        assert!(page.intersecting(start, end).is_empty());
        let old = page.scroll;
        assert!(page.scroll_gesture(POINT {
            x: page.content.right + 1,
            y: item.top
        }));
        assert!(page.scroll > old);
        assert!(!page.scroll_gesture(POINT {
            x: item.left,
            y: page.content.bottom + 20
        }));
    }
    #[test]
    fn rectangle_selection_uses_wrapped_item_heights_instead_of_row_pitch() {
        let mut page = Page::default();
        page.body = RECT {
            right: 420,
            bottom: 300,
            ..Default::default()
        };
        page.count = 100;
        page.set_mode(1, 96);
        let mut lines = vec![1; 100];
        lines[3] = 4;
        install_lines(&mut page, &lines);
        page.layout();
        assert_eq!(page.columns, 3);
        let tall = page.item_rect(3).unwrap();
        let short = page.item_rect(4).unwrap();
        assert!(tall.bottom > short.bottom + 30);
        let start = POINT {
            x: short.left + 2,
            y: short.bottom + 2,
        };
        let end = POINT {
            x: short.left + 12,
            y: short.bottom + 12,
        };
        assert!(page.intersecting(start, end).is_empty());
        assert_eq!(
            page.intersecting(
                POINT {
                    x: tall.left + 2,
                    ..start
                },
                POINT {
                    x: tall.left + 12,
                    ..end
                }
            ),
            BTreeSet::from([3])
        );
        page.scroll = 200.;
        let item = page.item_rect(6).unwrap();
        let start = page.content_point(POINT {
            x: item.left + 2,
            y: item.top + 2,
        });
        let end = page.content_point(POINT {
            x: item.left + 12,
            y: item.top + 12,
        });
        assert_eq!(page.intersecting(start, end), BTreeSet::from([6]));
    }
    #[test]
    fn typing_selects_prefixes_and_repeated_letters_cycle() {
        let entries: Vec<_> = ["Alpha", "Beta", "Bravo", "Тест", "Тихо"]
            .into_iter()
            .map(|name| Entry {
                path: name.into(),
                name: name.into(),
                label: name.into(),
                is_dir: false,
                attributes: 0,
                size: 0,
                modified: 0,
                created: 0,
                metadata: Default::default(),
            })
            .collect();
        let mut page = Page::default();
        page.count = entries.len();
        page.type_select('b', &entries);
        assert_eq!(page.cursor, Some(1));
        page.type_select('b', &entries);
        assert_eq!(page.cursor, Some(2));
        page.type_select('r', &entries);
        assert_eq!(page.cursor, Some(2));
        page.typed_at = None;
        page.type_select('Т', &entries);
        assert_eq!(page.cursor, Some(3));
        page.type_select('и', &entries);
        assert_eq!(page.cursor, Some(4));
    }
    #[test]
    fn viewport_work_is_bounded_for_a_million_rows_and_scroll_preserves_distance() {
        let mut page = Page::default();
        page.body = RECT {
            left: 0,
            top: 0,
            right: 1100,
            bottom: 700,
        };
        page.count = 1_000_000;
        page.layout();
        assert!(page.limit > 20_000_000.);
        for _ in 0..120 {
            page.wheel(-120);
        }
        assert_eq!(page.scroll, 10080.);
        page.scroll_to(100.);
        let last = page.item_rect(999_999).unwrap();
        assert!(last.bottom <= page.content.bottom + 1);
        assert!((page.scroll_state().0 - 100.).abs() < 0.001);
    }
    #[test]
    fn ctrl_shift_selection_and_keyboard_reveal_correct_items() {
        let mut page = Page::default();
        page.body = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        page.count = 1000;
        page.layout();
        page.click(Some(4), false, false, 1000);
        page.click(Some(8), false, true, 1000);
        assert_eq!(page.selected.len(), 5);
        page.click(Some(6), true, false, 1000);
        assert!(!page.selected.contains(&6));
        page.key(VK_END.0, false, false, 1000);
        assert_eq!(page.cursor, Some(999));
        assert_eq!(page.selected.len(), 1);
        let rect = page.item_rect(999).unwrap();
        assert!(rect.bottom <= page.content.bottom);
    }
}
