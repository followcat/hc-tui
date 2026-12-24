//! Unicode placeholder images: a `U=1` placement plus `U+10EEEE` cells
//! come out as ordinary placements a host without placeholder support can
//! draw.

use hc_vt::{KittyPlacement, Vt};

/// Row/column marks for 0, 1, 2 and 3, from the protocol's table.
const MARKS: [char; 4] = ['\u{305}', '\u{30D}', '\u{30E}', '\u{310}'];
/// Foreground color carrying image id 7.
const ID_7: &str = "\x1b[38;2;0;0;7m";

/// A VT with 10x20 pixel cells holding a black `width`x`height` image 7
/// and a virtual placement of it.
fn vt_with(width: usize, height: usize, control: &str) -> Vt {
    let mut vt = Vt::new(40, 10, 1 << 20);
    vt.enable_kitty_graphics().unwrap();
    // Three zero bytes per pixel are four base64 `A`s.
    let pixels = "AAAA".repeat(width * height);
    vt.feed(
        format!("\x1b_Ga=T,U=1,q=2,f=24,s={width},v={height},{control};{pixels}\x1b\\").as_bytes(),
    );
    vt
}

fn cell(row: usize, col: usize) -> String {
    format!("\u{10EEEE}{}{}", MARKS[row], MARKS[col])
}

/// Prints image rows `rows` and columns `0..cols` with the top-left cell at
/// the 1-based screen position.
fn print(vt: &mut Vt, (y, x): (usize, usize), rows: std::ops::Range<usize>, cols: usize) {
    for (line, row) in rows.enumerate() {
        let cells: String = (0..cols).map(|col| cell(row, col)).collect();
        vt.feed(format!("\x1b[{};{x}H{ID_7}{cells}\x1b[39m", y + line).as_bytes());
    }
}

/// `(col, row, cols, rows)` and `(x, y, width, height)` of the source.
type Geometry = ((i32, i32, u32, u32), (u32, u32, u32, u32));

fn geometry(p: &KittyPlacement) -> Geometry {
    (
        (p.col, p.row, p.cols, p.rows),
        (p.source_x, p.source_y, p.source_width, p.source_height),
    )
}

fn shown(vt: &Vt) -> Vec<Geometry> {
    vt.kitty_placements()
        .unwrap()
        .iter()
        .map(geometry)
        .collect()
}

#[test]
fn placeholder_cells_become_one_placement() {
    // What Claude Code sends: an explicit placement id the cells omit.
    let mut vt = vt_with(40, 40, "i=7,p=1,c=4,r=2");
    assert!(shown(&vt).is_empty(), "nothing shows before the cells do");
    print(&mut vt, (3, 6), 0..2, 4);
    assert_eq!(shown(&vt), [((5, 2, 4, 2), (0, 0, 40, 40))]);
    let placement = &vt.kitty_placements().unwrap()[0];
    assert_eq!((placement.image_id, placement.placement_id), (7, 1));
    assert_eq!(placement.z, -1);
}

#[test]
fn cells_without_marks_continue_the_run() {
    let mut vt = vt_with(40, 20, "i=7,c=4,r=1");
    vt.feed(format!("{ID_7}{}\u{10EEEE}\u{10EEEE}\u{10EEEE}", cell(0, 0)).as_bytes());
    assert_eq!(shown(&vt), [((0, 0, 4, 1), (0, 0, 40, 20))]);
}

#[test]
fn text_over_the_image_leaves_the_parts_beside_it() {
    let mut vt = vt_with(40, 20, "i=7,c=4,r=1");
    print(&mut vt, (1, 1), 0..1, 4);
    vt.feed(b"\x1b[1;2Hx");
    assert_eq!(
        shown(&vt),
        [
            ((0, 0, 1, 1), (0, 0, 10, 20)),
            ((2, 0, 2, 1), (20, 0, 20, 20)),
        ]
    );
}

#[test]
fn a_program_scrolling_its_image_shows_the_lower_part() {
    // A full-screen program redraws only the image rows still in view.
    let mut vt = vt_with(40, 60, "i=7,c=4,r=3");
    print(&mut vt, (1, 1), 1..3, 4);
    assert_eq!(shown(&vt), [((0, 0, 4, 2), (0, 20, 40, 40))]);
}

#[test]
fn a_wide_image_keeps_its_shape_centered_in_the_grid() {
    // 40x20 pixels in a 40x60 pixel box: one row, the middle one.
    let mut vt = vt_with(40, 20, "i=7,c=4,r=3");
    print(&mut vt, (1, 1), 0..3, 4);
    assert_eq!(shown(&vt), [((0, 1, 4, 1), (0, 0, 40, 20))]);
}

#[test]
fn a_placement_without_a_size_takes_the_image_size() {
    let mut vt = vt_with(20, 20, "i=7");
    print(&mut vt, (1, 1), 0..1, 2);
    assert_eq!(shown(&vt), [((0, 0, 2, 1), (0, 0, 20, 20))]);
}

#[test]
fn the_underline_color_picks_the_placement() {
    let mut vt = vt_with(40, 40, "i=7,p=1,c=4,r=2");
    vt.feed(b"\x1b_Ga=p,U=1,q=2,i=7,p=2,c=2,r=1;\x1b\\");
    vt.feed(format!("{ID_7}\x1b[58;2;0;0;2m{}{}", cell(0, 0), cell(0, 1)).as_bytes());
    let placements = vt.kitty_placements().unwrap();
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].placement_id, 2);
}

#[test]
fn erased_cells_and_unknown_images_show_nothing() {
    let mut vt = vt_with(40, 20, "i=7,c=4,r=1");
    vt.feed(format!("\x1b[38;2;0;0;9m{}", cell(0, 0)).as_bytes());
    assert!(shown(&vt).is_empty());
    print(&mut vt, (2, 1), 0..1, 4);
    assert_eq!(shown(&vt).len(), 1);
    vt.feed(b"\x1b[2;1H\x1b[2K");
    assert!(shown(&vt).is_empty());
}

#[test]
fn a_third_mark_extends_the_image_id_to_32_bits() {
    let mut vt = Vt::new(40, 10, 0);
    vt.enable_kitty_graphics().unwrap();
    let id = (2 << 24) | 7;
    vt.feed(format!("\x1b_Ga=T,U=1,q=2,f=24,s=1,v=1,i={id},c=1,r=1;AAAA\x1b\\").as_bytes());
    vt.feed(format!("{ID_7}{}{}", cell(0, 0), MARKS[2]).as_bytes());
    let placements = vt.kitty_placements().unwrap();
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].image_id, id);
}

#[test]
fn a_placeholder_image_stays_behind_whatever_z_the_program_asks_for() {
    let mut vt = vt_with(40, 20, "i=7,c=4,r=1,z=5");
    print(&mut vt, (1, 1), 0..1, 4);
    assert_eq!(vt.kitty_placements().unwrap()[0].z, -1);
}

#[test]
fn a_fractional_fit_keeps_the_image_part_in_every_row() {
    // 28 pixels centered in 40 cover 6..34: 14 pixels of each row.
    for (rows, expected) in [
        (0..2, ((0, 0, 4, 2), (0, 0, 40, 28))),
        (0..1, ((0, 0, 4, 1), (0, 0, 40, 14))),
        (1..2, ((0, 0, 4, 1), (0, 14, 40, 14))),
    ] {
        let mut vt = vt_with(40, 28, "i=7,c=4,r=2");
        print(&mut vt, (1, 1), rows, 4);
        assert_eq!(shown(&vt), [expected]);
    }
}

#[test]
fn a_tall_image_rounds_its_left_and_right_edges_apart() {
    // 24 pixels centered in 40 cover 8..32, so columns 0.8 to 3.2.
    let mut vt = vt_with(24, 40, "i=7,c=4,r=2");
    print(&mut vt, (1, 1), 0..2, 4);
    assert_eq!(shown(&vt), [((1, 0, 2, 2), (0, 0, 24, 40))]);
}

#[test]
fn an_image_thinner_than_a_cell_still_gets_one() {
    // 4 pixels centered in 40 cover 18..22, around the edge between rows.
    let mut vt = vt_with(40, 4, "i=7,c=4,r=2");
    print(&mut vt, (1, 1), 0..2, 4);
    assert_eq!(shown(&vt), [((0, 0, 4, 1), (0, 0, 40, 4))]);
}

#[test]
fn a_partly_covered_upscaled_image_keeps_its_last_source_pixel() {
    // Two source pixels over four cells; text covers the last cell, then
    // the middle ones.
    let mut vt = vt_with(2, 1, "i=7,c=4,r=1");
    print(&mut vt, (1, 1), 0..1, 4);
    vt.feed(b"\x1b[1;4Hx");
    assert_eq!(shown(&vt), [((0, 0, 3, 1), (0, 0, 2, 1))]);
    print(&mut vt, (1, 1), 0..1, 4);
    vt.feed(b"\x1b[1;2Hxx");
    assert_eq!(
        shown(&vt),
        [((0, 0, 1, 1), (0, 0, 1, 1)), ((3, 0, 1, 1), (1, 0, 1, 1)),]
    );
}

#[test]
fn only_the_next_image_row_directly_below_joins_a_rectangle() {
    let mut vt = vt_with(40, 60, "i=7,c=4,r=3");
    // The same image row twice, then its successor, a gap, and the last row.
    print(&mut vt, (1, 1), 0..1, 4);
    print(&mut vt, (2, 1), 0..2, 4);
    print(&mut vt, (5, 1), 2..3, 4);
    assert_eq!(
        shown(&vt),
        [
            ((0, 0, 4, 1), (0, 0, 40, 20)),
            ((0, 1, 4, 2), (0, 0, 40, 40)),
            ((0, 4, 4, 1), (0, 40, 40, 20)),
        ]
    );
}
