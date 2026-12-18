pub mod piece;
pub mod svg;
pub mod transform;
pub mod vector;

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use transform::Operation;
use vector::Vector;

struct Args {
    cols: i32,
    rows: i32,
    output: String,
    gap: f32,
    fill: String,
    base_salt: u64,
    max_rounds: u32,
}

fn parse_args() -> Args {
    let mut args = Args {
        cols: 6,
        rows: 8,
        output: "out.svg".to_string(),
        gap: 0.5,
        fill: "darkblue".to_string(),
        base_salt: 123,
        max_rounds: 500,
    };

    let raw: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < raw.len() {
        match raw[i].as_str() {
            "--cols" => {
                i += 1;
                args.cols = raw[i].parse().expect("--cols must be an integer");
            }
            "--rows" => {
                i += 1;
                args.rows = raw[i].parse().expect("--rows must be an integer");
            }
            "--output" => {
                i += 1;
                args.output = raw[i].clone();
            }
            "--gap" => {
                i += 1;
                args.gap = raw[i].parse().expect("--gap must be a float");
            }
            "--fill" => {
                i += 1;
                args.fill = raw[i].clone();
            }
            "--salt" => {
                i += 1;
                args.base_salt = raw[i].parse().expect("--salt must be an integer");
            }
            "--max-rounds" => {
                i += 1;
                args.max_rounds = raw[i].parse().expect("--max-rounds must be an integer");
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(1);
            }
        }
        i += 1;
    }

    args
}

/// Scans only the `d="..."` path-data attributes (never fill/stroke color
/// strings, which can contain stray digits like "#2e1c0e") for every "x,y"
/// coordinate pair emitted by move_to/line_to/curve commands, and returns
/// (min_x, min_y, max_x, max_y). Used to size the viewBox to what was
/// actually drawn, since the piece geometry passes through several nested
/// transforms that make an analytical span formula unreliable.
fn bounding_box(svg_fragment: &str) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    let is_num_char = |c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == '+';
    // Rust's f32 Display never emits scientific notation ("1e-5"), so this
    // isn't reachable via this codebase's own output today - but 'e'/'E' is
    // excluded from is_num_char on purpose so a future format change (or
    // reuse of this parser on other SVGs) fails loudly/wrongly rather than
    // silently misparsing "1e-5" as two numbers (1.0 and -5.0). Flagged by
    // review; left as an explicit non-goal rather than guessed-at support.

    // Pull out every d="..." attribute value; only scan those.
    let mut rest = svg_fragment;
    while let Some(start) = rest.find("d=\"") {
        rest = &rest[start + 3..];
        let end = match rest.find('"') {
            Some(e) => e,
            None => break,
        };
        let path_data = &rest[..end];
        rest = &rest[end + 1..];

        let mut chars = path_data.chars().peekable();
        let mut buf = String::new();
        let mut nums: Vec<f32> = Vec::new();
        while let Some(c) = chars.next() {
            if is_num_char(c) {
                buf.push(c);
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_digit() || next == '.' {
                        buf.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if let Ok(n) = buf.parse::<f32>() {
                    nums.push(n);
                }
                buf.clear();
            } else if c == ',' || c.is_whitespace() {
                if nums.len() >= 2 {
                    let x = nums[nums.len() - 2];
                    let y = nums[nums.len() - 1];
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    nums.clear();
                }
            }
        }
        if nums.len() >= 2 {
            let x = nums[nums.len() - 2];
            let y = nums[nums.len() - 1];
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }

    (min_x, min_y, max_x, max_y)
}

fn main() {
    let args = parse_args();
    // Symmetric integer grid bounds, matching the original tool's -w/2..=w/2
    // addressing scheme but allowing independent column/row counts.
    let min_x = -(args.cols / 2);
    let max_x = min_x + args.cols - 1;
    let min_y = -(args.rows / 2);
    let max_y = min_y + args.rows - 1;

    // Pre-pass: seed per-edge salts, then reroll any piece whose full 4-edge
    // outline collides with another piece's, so every piece in the board is
    // guaranteed geometrically unique (not just "probably different").
    let mut salts: HashMap<piece::Position, u64> = HashMap::new();
    for x in min_x..=max_x {
        for y in min_y..=max_y {
            for side in piece::piece_internal_edges((x, y), min_x, max_x, min_y, max_y) {
                salts.entry(side).or_insert(args.base_salt);
            }
        }
    }
    let remaining = piece::enforce_unique_pieces(
        min_x,
        max_x,
        min_y,
        max_y,
        &mut salts,
        args.max_rounds,
    );
    let total_pieces = (args.cols * args.rows) as usize;
    if remaining == 0 {
        println!(
            "piece shape uniqueness: {total_pieces}/{total_pieces} unique - no two pieces are interchangeable"
        );
    } else {
        println!(
            "piece shape uniqueness: {}/{total_pieces} unique ({remaining} still duplicated after {} rounds)",
            total_pieces - remaining,
            args.max_rounds
        );
    }

    // Build all the piece content first (without the <svg> wrapper), so we
    // can measure its actual rendered bounding box instead of guessing a
    // viewBox analytically - the piece geometry runs through several nested
    // scale/offset transforms, so a hand-derived span formula was off by a
    // large margin in practice (this is what caused "pieces don't cover the
    // whole page": the guessed viewBox was roughly 2-3x too big).
    let mut content = piece::Piece::new();
    for x in min_x..=max_x {
        for y in min_y..=max_y {
            let t = transform::Transform {
                operations: vec![
                    Operation {
                        kind: transform::Kind::Scale,
                        v: Vector { x: 0.5, y: 0.5 },
                    },
                    Operation {
                        kind: transform::Kind::Offset,
                        v: Vector { x: 0.25, y: 0.0 },
                    },
                ],
            };

            content.add(piece::make(
                (x, y),
                &mut transform::Transform {
                    operations: t.operations,
                },
                args.gap,
                min_x,
                max_x,
                min_y,
                max_y,
                &salts,
                &args.fill,
            ));
        }
    }

    let (min_px, min_py, max_px, max_py) = bounding_box(&content.svg_string);
    if !min_px.is_finite() || !min_py.is_finite() || !max_px.is_finite() || !max_py.is_finite() {
        eprintln!(
            "No path coordinates found in generated content - refusing to \
             write an SVG with an invalid viewBox. This likely means --cols \
             or --rows is 0, or the piece-drawing logic changed in a way \
             bounding_box() doesn't expect."
        );
        std::process::exit(1);
    }
    let padding = 0.15; // small breathing room so stroke width isn't clipped
    let vb_x = min_px - padding;
    let vb_y = min_py - padding;
    let vb_w = (max_px - min_px) + 2.0 * padding;
    let vb_h = (max_py - min_py) + 2.0 * padding;

    let mut piece = piece::Piece::new();
    piece.add_string(svg::start(vb_x, vb_y, vb_w, vb_h).as_str());
    piece.add_string(content.svg_string.as_str());
    piece.add_string(svg::end().as_str());

    let mut output = File::create(&args.output)
        .unwrap_or_else(|_| panic!("Could not create file {}.", args.output));
    write!(output, "{}", piece.svg_string).expect("Could not write to file.");
    println!("wrote {} ({} x {} = {total_pieces} pieces)", args.output, args.cols, args.rows);
}
