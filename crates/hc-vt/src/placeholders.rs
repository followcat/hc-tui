// Derived from Ghostty src/terminal/kitty/graphics_unicode.zig (MIT).
//! Unicode placeholder images. A program stores a virtual placement
//! (`U=1`) and prints `U+10EEEE` cells where the picture goes: the
//! foreground color names the image, the underline color optionally names
//! the placement, and combining marks give the cell's row and column in
//! the picture. This module turns those cells into ordinary placements, so
//! the host terminal does not need placeholder support of its own.

use std::collections::HashMap;
use std::mem;

use crate::Error;
use crate::ffi;
use crate::graphics::{KittyImageInfo, KittyPlacement, check};
use crate::screen_text::{KITTY_UNICODE_PLACEHOLDER, grid_ref_graphemes};
use crate::vt::Vt;

/// A stored `U=1` placement: the grid its placeholder cells index into.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VirtualPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    /// Zero means "as many cells as the image's pixels need".
    pub cols: u32,
    pub rows: u32,
}

/// What one placeholder cell says. Missing marks continue the cell to its
/// left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    image_low: u32,
    image_high: Option<u32>,
    placement_id: u32,
    row: Option<u32>,
    col: Option<u32>,
}

/// A rectangle of placeholder cells showing one contiguous image part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    image_id: u32,
    placement_id: u32,
    /// Viewport cell of the top-left corner.
    x: u32,
    y: u32,
    /// Cell of the image grid shown there.
    image_col: u32,
    image_row: u32,
    cols: u32,
    rows: u32,
}

impl Run {
    fn start(mark: Mark, x: u32, y: u32) -> Self {
        Self {
            image_id: mark.image_low | (mark.image_high.unwrap_or(0) << 24),
            placement_id: mark.placement_id,
            x,
            y,
            image_col: mark.col.unwrap_or(0),
            image_row: mark.row.unwrap_or(0),
            cols: 1,
            rows: 1,
        }
    }

    /// Whether the cell right of this one-row run continues it.
    fn continues(&self, mark: Mark) -> bool {
        self.image_id & 0x00FF_FFFF == mark.image_low
            && self.placement_id == mark.placement_id
            && mark.row.is_none_or(|row| row == self.image_row)
            && mark.col.is_none_or(|col| col == self.image_col + self.cols)
            && mark
                .image_high
                .is_none_or(|high| high == self.image_id >> 24)
    }

    /// What a run shares with the one it stacks on in the row above. No two
    /// runs of one row have the same key, because their `x` differs.
    fn column_key(&self) -> (u32, u32, u32, u32, u32) {
        (
            self.image_id,
            self.placement_id,
            self.x,
            self.cols,
            self.image_col,
        )
    }
}

impl Vt {
    /// Ordinary placements for the placeholder cells in the viewport.
    pub(crate) fn placeholder_placements(
        &self,
        virtuals: &[VirtualPlacement],
    ) -> Result<Vec<KittyPlacement>, Error> {
        // No placement id in the cell (0) means any placement of the image:
        // the one with the lowest id.
        let mut targets: HashMap<(u32, u32), &VirtualPlacement> = HashMap::new();
        for v in virtuals {
            targets.entry((v.image_id, v.placement_id)).or_insert(v);
            let any = targets.entry((v.image_id, 0)).or_insert(v);
            if v.placement_id < any.placement_id {
                *any = v;
            }
        }
        let mut out = Vec::new();
        for run in self.placeholder_runs()? {
            let Some(target) = targets.get(&(run.image_id, run.placement_id)) else {
                continue;
            };
            if let Some(image) = self.kitty_image_info(run.image_id)
                && let Some(placement) = resolve(&run, target, image, self.cell_px())
            {
                out.push(placement);
            }
        }
        Ok(out)
    }

    fn placeholder_runs(&self) -> Result<Vec<Run>, Error> {
        let (cols, rows) = self.size()?;
        let mut runs: Vec<Run> = Vec::new();
        // Where the runs that reach the row above are in `runs`.
        let mut above: HashMap<_, usize> = HashMap::new();
        for y in 0..u32::from(rows) {
            let mut cell = self.viewport_ref(y)?;
            if !row_has_placeholder(&cell)? {
                above.clear();
                continue;
            }
            let mut row_runs: Vec<Run> = Vec::new();
            let mut open = false;
            for x in 0..cols {
                cell.x = x;
                let Some(mark) = read_mark(&cell)? else {
                    open = false;
                    continue;
                };
                match row_runs.last_mut() {
                    Some(run) if open && run.continues(mark) => run.cols += 1,
                    _ => row_runs.push(Run::start(mark, u32::from(x), y)),
                }
                open = true;
            }
            // Whole rectangles, not strips: fewer host placements and no
            // seams between rows.
            let mut current = HashMap::with_capacity(row_runs.len());
            for run in row_runs {
                let key = run.column_key();
                let at = match above.get(&key) {
                    Some(&at) if runs[at].image_row + runs[at].rows == run.image_row => {
                        runs[at].rows += 1;
                        at
                    }
                    _ => {
                        runs.push(run);
                        runs.len() - 1
                    }
                };
                current.insert(key, at);
            }
            above = current;
        }
        Ok(runs)
    }

    fn viewport_ref(&self, y: u32) -> Result<ffi::GridRef, Error> {
        let mut grid_ref = ffi::GridRef {
            size: mem::size_of::<ffi::GridRef>(),
            ..Default::default()
        };
        let point = ffi::Point {
            tag: ffi::POINT_TAG_VIEWPORT,
            value: ffi::PointValue {
                coordinate: ffi::PointCoordinate { x: 0, y },
            },
        };
        check(unsafe { ffi::ghostty_terminal_grid_ref(self.raw, point, &mut grid_ref) })?;
        Ok(grid_ref)
    }
}

fn row_has_placeholder(cell: &ffi::GridRef) -> Result<bool, Error> {
    let mut row: ffi::Row = 0;
    let mut has = false;
    unsafe {
        check(ffi::ghostty_grid_ref_row(cell, &mut row))?;
        check(ffi::ghostty_row_get(
            row,
            ffi::ROW_DATA_KITTY_VIRTUAL_PLACEHOLDER,
            (&raw mut has).cast(),
        ))?;
    }
    Ok(has)
}

fn read_mark(cell: &ffi::GridRef) -> Result<Option<Mark>, Error> {
    let text = grid_ref_graphemes(cell)?;
    if text.first() != Some(&KITTY_UNICODE_PLACEHOLDER) {
        return Ok(None);
    }
    // SAFETY: a plain-data C struct, for which zero is a valid pattern.
    let mut style: ffi::Style = unsafe { mem::zeroed() };
    style.size = mem::size_of::<ffi::Style>();
    check(unsafe { ffi::ghostty_grid_ref_style(cell, &mut style) })?;
    let index = |at: usize| text.get(at).and_then(|&cp| diacritic_index(cp));
    Ok(Some(Mark {
        image_low: color_id(style.fg_color),
        image_high: index(3).filter(|&high| high <= 0xFF),
        placement_id: color_id(style.underline_color),
        row: index(1),
        col: index(2),
    }))
}

/// The id a color carries: 24 bits of RGB, or a palette index.
fn color_id(color: ffi::StyleColor) -> u32 {
    // SAFETY: the tag says which union field is set.
    unsafe {
        match color.tag {
            ffi::COLOR_RGB => {
                let rgb = color.value.rgb;
                u32::from_be_bytes([0, rgb.r, rgb.g, rgb.b])
            }
            ffi::COLOR_PALETTE => u32::from(color.value.palette),
            _ => 0,
        }
    }
}

fn diacritic_index(cp: u32) -> Option<u32> {
    DIACRITICS.binary_search(&cp).ok().map(|at| at as u32)
}

/// Fits the image into its grid, keeping its shape and centering it, then
/// takes the part `run` shows. `None` when the run shows only the margin.
///
/// ceiling: each edge of the fitted image snaps to its nearest cell edge,
/// because the host places in whole cells, so the picture stretches by up to
/// half a cell per edge. One too thin to reach two edges gets one cell.
fn resolve(
    run: &Run,
    target: &VirtualPlacement,
    image: KittyImageInfo,
    (cell_w, cell_h): (u32, u32),
) -> Option<KittyPlacement> {
    if image.width == 0 || image.height == 0 || cell_w == 0 || cell_h == 0 {
        return None;
    }
    let or_natural = |cells: u32, pixels: u32, cell: u32| match cells {
        0 => pixels.div_ceil(cell),
        cells => cells,
    };
    let grid_cols = or_natural(target.cols, image.width, cell_w);
    let grid_rows = or_natural(target.rows, image.height, cell_h);
    let (image_w, image_h) = (u128::from(image.width), u128::from(image.height));
    let box_w = u128::from(grid_cols) * u128::from(cell_w);
    let box_h = u128::from(grid_rows) * u128::from(cell_h);
    // The scale as a fraction: the tighter axis fills its side of the box.
    let (num, den) = if image_w * box_h > image_h * box_w {
        (box_w, image_w)
    } else {
        (box_h, image_h)
    };
    let x = fitted_cells(grid_cols, cell_w, image_w * num, den).shown(
        run.image_col,
        run.cols,
        image.width,
    )?;
    let y = fitted_cells(grid_rows, cell_h, image_h * num, den).shown(
        run.image_row,
        run.rows,
        image.height,
    )?;
    Some(KittyPlacement {
        image_id: run.image_id,
        placement_id: target.placement_id,
        // Behind text and ordinary placements whatever the program asked
        // for, as Ghostty and kitty draw placeholder images.
        z: -1,
        col: (run.x + x.skipped) as i32,
        row: (run.y + y.skipped) as i32,
        cols: x.cells,
        rows: y.cells,
        pixel_width: x.cells.saturating_mul(cell_w),
        pixel_height: y.cells.saturating_mul(cell_h),
        source_x: x.source,
        source_y: y.source,
        source_width: x.source_len,
        source_height: y.source_len,
        x_offset: 0,
        y_offset: 0,
    })
}

/// The grid cells the image covers on one axis.
struct Fitted {
    start: u32,
    end: u32,
}

/// Centers an image `num / den` pixels long in `grid` cells and rounds each
/// edge on its own. Integers keep an edge halfway between cells exact.
fn fitted_cells(grid: u32, cell: u32, num: u128, den: u128) -> Fitted {
    let doubled_box = u128::from(grid) * u128::from(cell) * den;
    let doubled_cell = 2 * den * u128::from(cell);
    let round = |edge: u128| ((2 * edge + doubled_cell) / (2 * doubled_cell)) as u32;
    let start = round(doubled_box - num);
    let end = round(doubled_box + num);
    if start < end {
        return Fitted { start, end };
    }
    let middle = grid.saturating_sub(1) / 2;
    Fitted {
        start: middle,
        end: middle + 1,
    }
}

/// One axis of a run: the margin cells skipped, the cells drawn and the
/// source pixels they show.
struct Span {
    skipped: u32,
    cells: u32,
    source: u32,
    source_len: u32,
}

impl Fitted {
    /// The part of the image in the `cells` grid cells from `first`. Source
    /// edges come from absolute cells, so neighboring runs share them.
    fn shown(&self, first: u32, cells: u32, pixels: u32) -> Option<Span> {
        let start = first.max(self.start);
        let end = first.saturating_add(cells).min(self.end);
        if start >= end {
            return None;
        }
        let fitted = u64::from(self.end - self.start);
        let pixels = u64::from(pixels);
        let from = u64::from(start - self.start) * pixels;
        let to = u64::from(end - self.start) * pixels;
        let round = |edge: u64| (2 * edge + fitted) / (2 * fitted);
        let (mut source, mut source_end) = (round(from), round(to));
        if source == source_end {
            // Less than a source pixel: the one under the middle.
            source = (from + to) / (2 * fitted);
            source_end = source + 1;
        }
        Some(Span {
            skipped: start - first,
            cells: end - start,
            source: source as u32,
            source_len: (source_end - source) as u32,
        })
    }
}

/// The protocol's row/column marks; a mark's position is its value. From
/// kitty's `rowcolumn-diacritics.txt`.
#[rustfmt::skip]
const DIACRITICS: [u32; 297] = [
    0x0305, 0x030D, 0x030E, 0x0310, 0x0312, 0x033D, 0x033E, 0x033F, 0x0346, 0x034A, 0x034B,
    0x034C, 0x0350, 0x0351, 0x0352, 0x0357, 0x035B, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367,
    0x0368, 0x0369, 0x036A, 0x036B, 0x036C, 0x036D, 0x036E, 0x036F, 0x0483, 0x0484, 0x0485,
    0x0486, 0x0487, 0x0592, 0x0593, 0x0594, 0x0595, 0x0597, 0x0598, 0x0599, 0x059C, 0x059D,
    0x059E, 0x059F, 0x05A0, 0x05A1, 0x05A8, 0x05A9, 0x05AB, 0x05AC, 0x05AF, 0x05C4, 0x0610,
    0x0611, 0x0612, 0x0613, 0x0614, 0x0615, 0x0616, 0x0617, 0x0657, 0x0658, 0x0659, 0x065A,
    0x065B, 0x065D, 0x065E, 0x06D6, 0x06D7, 0x06D8, 0x06D9, 0x06DA, 0x06DB, 0x06DC, 0x06DF,
    0x06E0, 0x06E1, 0x06E2, 0x06E4, 0x06E7, 0x06E8, 0x06EB, 0x06EC, 0x0730, 0x0732, 0x0733,
    0x0735, 0x0736, 0x073A, 0x073D, 0x073F, 0x0740, 0x0741, 0x0743, 0x0745, 0x0747, 0x0749,
    0x074A, 0x07EB, 0x07EC, 0x07ED, 0x07EE, 0x07EF, 0x07F0, 0x07F1, 0x07F3, 0x0816, 0x0817,
    0x0818, 0x0819, 0x081B, 0x081C, 0x081D, 0x081E, 0x081F, 0x0820, 0x0821, 0x0822, 0x0823,
    0x0825, 0x0826, 0x0827, 0x0829, 0x082A, 0x082B, 0x082C, 0x082D, 0x0951, 0x0953, 0x0954,
    0x0F82, 0x0F83, 0x0F86, 0x0F87, 0x135D, 0x135E, 0x135F, 0x17DD, 0x193A, 0x1A17, 0x1A75,
    0x1A76, 0x1A77, 0x1A78, 0x1A79, 0x1A7A, 0x1A7B, 0x1A7C, 0x1B6B, 0x1B6D, 0x1B6E, 0x1B6F,
    0x1B70, 0x1B71, 0x1B72, 0x1B73, 0x1CD0, 0x1CD1, 0x1CD2, 0x1CDA, 0x1CDB, 0x1CE0, 0x1DC0,
    0x1DC1, 0x1DC3, 0x1DC4, 0x1DC5, 0x1DC6, 0x1DC7, 0x1DC8, 0x1DC9, 0x1DCB, 0x1DCC, 0x1DD1,
    0x1DD2, 0x1DD3, 0x1DD4, 0x1DD5, 0x1DD6, 0x1DD7, 0x1DD8, 0x1DD9, 0x1DDA, 0x1DDB, 0x1DDC,
    0x1DDD, 0x1DDE, 0x1DDF, 0x1DE0, 0x1DE1, 0x1DE2, 0x1DE3, 0x1DE4, 0x1DE5, 0x1DE6, 0x1DFE,
    0x20D0, 0x20D1, 0x20D4, 0x20D5, 0x20D6, 0x20D7, 0x20DB, 0x20DC, 0x20E1, 0x20E7, 0x20E9,
    0x20F0, 0x2CEF, 0x2CF0, 0x2CF1, 0x2DE0, 0x2DE1, 0x2DE2, 0x2DE3, 0x2DE4, 0x2DE5, 0x2DE6,
    0x2DE7, 0x2DE8, 0x2DE9, 0x2DEA, 0x2DEB, 0x2DEC, 0x2DED, 0x2DEE, 0x2DEF, 0x2DF0, 0x2DF1,
    0x2DF2, 0x2DF3, 0x2DF4, 0x2DF5, 0x2DF6, 0x2DF7, 0x2DF8, 0x2DF9, 0x2DFA, 0x2DFB, 0x2DFC,
    0x2DFD, 0x2DFE, 0x2DFF, 0xA66F, 0xA67C, 0xA67D, 0xA6F0, 0xA6F1, 0xA8E0, 0xA8E1, 0xA8E2,
    0xA8E3, 0xA8E4, 0xA8E5, 0xA8E6, 0xA8E7, 0xA8E8, 0xA8E9, 0xA8EA, 0xA8EB, 0xA8EC, 0xA8ED,
    0xA8EE, 0xA8EF, 0xA8F0, 0xA8F1, 0xAAB0, 0xAAB2, 0xAAB3, 0xAAB7, 0xAAB8, 0xAABE, 0xAABF,
    0xAAC1, 0xFE20, 0xFE21, 0xFE22, 0xFE23, 0xFE24, 0xFE25, 0xFE26, 0x10A0F, 0x10A38, 0x1D185,
    0x1D186, 0x1D187, 0x1D188, 0x1D189, 0x1D1AA, 0x1D1AB, 0x1D1AC, 0x1D1AD, 0x1D242, 0x1D243, 0x1D244,
];
