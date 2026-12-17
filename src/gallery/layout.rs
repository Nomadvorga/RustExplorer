use super::data::Entry;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Box2 {
    pub fn blend(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
            w: self.w + (other.w - self.w) * t,
            h: self.h + (other.h - self.h) * t,
        }
    }
}
pub struct Group {
    pub year: u16,
    pub month: u16,
    pub y: f32,
}
#[derive(Default)]
pub struct Layout {
    pub tiles: Vec<Box2>,
    pub groups: Vec<Group>,
    pub height: f32,
}

pub fn arrange(entries: &[Entry], width: f32, target: f32) -> Layout {
    let mut result = Layout::default();
    let width = (width - 32.).max(32.);
    let gap = 4.;
    let mut y = 8.;
    let mut start = 0;
    while start < entries.len() {
        let date = (entries[start].year, entries[start].month);
        result.groups.push(Group {
            year: date.0,
            month: date.1,
            y,
        });
        y += 40.;
        let end = entries[start..]
            .iter()
            .position(|e| (e.year, e.month) != date)
            .map_or(entries.len(), |offset| start + offset);
        while start < end {
            let mut next = start;
            let mut aspect = 0.;
            while next < end {
                aspect += entries[next].aspect;
                next += 1;
                if aspect * target + gap * (next - start - 1) as f32 >= width {
                    break;
                }
            }
            let height =
                ((width - gap * (next - start - 1) as f32) / aspect.max(0.1)).min(target * 1.35);
            let height = if next == end {
                height.min(target)
            } else {
                height
            }
            .max(12.);
            let mut x = 16.;
            for entry in &entries[start..next] {
                let w = (height * entry.aspect).min(width);
                result.tiles.push(Box2 { x, y, w, h: height });
                x += w + gap;
            }
            y += height + gap;
            start = next;
        }
        y += 16.;
    }
    result.height = y + 16.;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entries() -> Vec<Entry> {
        (0..1000)
            .map(|i| Entry {
                path: format!("{i}.png"),
                name: format!("{i}"),
                date: 1000 - i,
                year: 2026,
                month: if i < 510 { 12 } else { 11 },
                aspect: [0.4, 1., 1.7778, 3.5][i as usize % 4],
                stamp: (1, 1),
            })
            .collect()
    }
    #[test]
    fn justified_rows_fit_without_overlap_and_keep_month_order() {
        for width in [420., 800., 1400.] {
            let entries = entries();
            let layout = arrange(&entries, width, 160.);
            assert_eq!(layout.tiles.len(), entries.len());
            assert_eq!(layout.groups.len(), 2);
            for (i, r) in layout.tiles.iter().enumerate() {
                assert!(r.x >= 16. && r.x + r.w <= width - 15.5 && r.h > 0.);
                if i > 0 {
                    let previous = layout.tiles[i - 1];
                    assert!(r.y > previous.y || r.x >= previous.x + previous.w + 3.9);
                }
            }
        }
    }
}
