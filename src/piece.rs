use crate::svg;
use crate::transform;
use crate::vector;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Eq, PartialEq, Hash, Debug)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

pub struct Piece {
    pub svg_string: String,
    pub control_points: Vec<vector::Vector>,
}

impl Piece {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            svg_string: String::new(),
            control_points: Vec::new(),
        }
    }

    pub fn add_string(&mut self, svg_string: &str) {
        self.svg_string += svg_string;
    }

    pub fn add(&mut self, mut svg_string: Self) {
        self.svg_string += svg_string.svg_string.as_str();
        self.control_points.append(&mut svg_string.control_points);
    }
}

pub type SaltMap = HashMap<Position, u64>;

/// Edge identity used by both edge rendering and the uniqueness planner:
/// normalizes a (piece origin, side_index) pair to the shared Position two
/// neighboring pieces both reference for their common edge.
#[must_use]
pub fn edge_position(x: i32, y: i32, side_index: u16) -> Position {
    let mut pos = Position { x, y };
    if side_index == 1 {
        pos.x += 1;
    }
    if side_index == 2 {
        pos.y += 1;
    }
    pos
}

fn edge_hash(pos: Position, salt: u64) -> u64 {
    let mut hasher = DefaultHasher::new();
    pos.hash(&mut hasher);
    salt.hash(&mut hasher);
    hasher.finish()
}

/// (parity, x-bucket, y-bucket) derived purely from the hash - same formula
/// as the original hardcoded-salt version, just parameterized.
fn edge_variant_values(hash: u64) -> (f32, u64, u64) {
    let parity = if hash % 2 == 0 { 1.0 } else { -1.0 };
    (parity, hash % 30, hash % 15)
}

/// Fingerprint of one edge as a specific piece sees it: whether it's a
/// border (flat) edge, and if not, the sign + shape buckets after this
/// side's own orientation flip is applied. Two edges with an identical
/// fingerprint are visually/geometrically interchangeable.
pub type EdgeSignature = (bool, i32, u64, u64);

#[must_use]
pub fn edge_signature(
    x: i32,
    y: i32,
    side_index: u16,
    border: bool,
    salts: &SaltMap,
) -> EdgeSignature {
    if border {
        return (true, 0, 0, 0);
    }
    let pos = edge_position(x, y, side_index);
    let salt = *salts.get(&pos).unwrap_or(&123);
    let hash = edge_hash(pos, salt);
    let (parity, bx, by) = edge_variant_values(hash);
    let mut inverted = parity;
    if side_index == 2 || side_index == 3 {
        inverted *= -1.0;
    }
    (false, if inverted > 0.0 { 1 } else { -1 }, bx, by)
}

/// Full 4-edge fingerprint of a piece - two pieces with the same signature
/// would be physically interchangeable (even ignoring any printed image).
#[must_use]
pub fn piece_signature(
    origin: (i32, i32),
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    salts: &SaltMap,
) -> Vec<EdgeSignature> {
    (0u16..4)
        .map(|i| {
            let border = match i {
                0 => origin.1 == min_y,
                1 => origin.0 == max_x,
                2 => origin.1 == max_y,
                3 => origin.0 == min_x,
                _ => unreachable!(),
            };
            edge_signature(origin.0, origin.1, i, border, salts)
        })
        .collect()
}

/// All non-border edge Positions touched by a piece - candidates to reroll
/// if this piece collides with another.
#[must_use]
pub fn piece_internal_edges(
    origin: (i32, i32),
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
) -> Vec<Position> {
    let mut edges = Vec::new();
    if origin.1 != min_y {
        edges.push(edge_position(origin.0, origin.1, 0));
    }
    if origin.0 != max_x {
        edges.push(edge_position(origin.0, origin.1, 1));
    }
    if origin.1 != max_y {
        edges.push(edge_position(origin.0, origin.1, 2));
    }
    if origin.0 != min_x {
        edges.push(edge_position(origin.0, origin.1, 3));
    }
    edges
}

/// Rerolls colliding pieces' salts until every piece in the grid has a
/// unique 4-edge signature (or `max_rounds` is exhausted). Returns the
/// number of pieces still colliding after the last round (0 = fully unique).
pub fn enforce_unique_pieces(
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    salts: &mut SaltMap,
    max_rounds: u32,
) -> usize {
    for _round in 0..max_rounds {
        let mut seen: HashMap<Vec<EdgeSignature>, (i32, i32)> = HashMap::new();
        let mut collisions: Vec<(i32, i32)> = Vec::new();
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                let sig = piece_signature((x, y), min_x, max_x, min_y, max_y, salts);
                if seen.contains_key(&sig) {
                    collisions.push((x, y));
                } else {
                    seen.insert(sig, (x, y));
                }
            }
        }
        if collisions.is_empty() {
            return 0;
        }
        for (x, y) in &collisions {
            let candidates = piece_internal_edges((*x, *y), min_x, max_x, min_y, max_y);
            // Reroll every internal edge of a colliding piece - cheaper than
            // picking just one and often resolves multi-way collisions faster.
            for pos in candidates {
                let entry = salts.entry(pos).or_insert(123);
                *entry += 1;
            }
        }
    }
    // Final count of still-colliding pieces, for reporting.
    let mut seen: HashMap<Vec<EdgeSignature>, (i32, i32)> = HashMap::new();
    let mut remaining = 0;
    for x in min_x..=max_x {
        for y in min_y..=max_y {
            let sig = piece_signature((x, y), min_x, max_x, min_y, max_y, salts);
            if seen.contains_key(&sig) {
                remaining += 1;
            } else {
                seen.insert(sig, (x, y));
            }
        }
    }
    remaining
}

fn draw_side_variant(
    t: &transform::Transform,
    x: i32,
    y: i32,
    side_index: u16,
    border: bool,
    salts: &SaltMap,
) -> Piece {
    let mut res = Piece::new();

    let pos = edge_position(x, y, side_index);
    let salt = *salts.get(&pos).unwrap_or(&123);
    let hash = edge_hash(pos, salt);
    let (parity, bx, by) = edge_variant_values(hash);

    let mut inverted = parity;
    if side_index == 2 || side_index == 3 {
        inverted *= -1.0;
    }

    if border {
        inverted = 0.0;
    }

    let mut points = vec![
        vector::Vector { x: 0.25, y: 0.50 }, // 0
        vector::Vector { x: 0.50, y: 0.50 }, // 1
        vector::Vector {
            x: 0.25,
            y: 0.25f32.mul_add(inverted, 0.50),
        }, // 2
        vector::Vector {
            x: 0.00,
            y: 0.50f32.mul_add(inverted, 0.50),
        }, // 3
        vector::Vector {
            x: 1.00,
            y: 0.50f32.mul_add(inverted, 0.50),
        }, // 4
        vector::Vector {
            x: 0.75,
            y: 0.25f32.mul_add(inverted, 0.50),
        }, // 5
        vector::Vector { x: 0.50, y: 0.50 }, // 6
        vector::Vector { x: 0.75, y: 0.50 }, // 7
        vector::Vector { x: 1.50, y: 0.50 }, // 8
    ];

    let x = (bx as f32) / 50.0 - 0.25;
    let y = (by as f32) / 50.0 - 0.0;

    let skew = vector::Vector {
        x: x * inverted,
        y: y * inverted,
    };
    points[1] += skew;
    points[2] += skew;
    points[3] += skew;
    points[4] += skew;
    points[5] += skew;
    points[6] += skew;

    res.add_string(svg::draw_quadratic_curve(t, points[0], points[1], points[2]).as_str());

    res.add_string(svg::draw_quadratic_curve(t, points[3], points[4], points[5]).as_str());

    res.add_string(svg::draw_quadratic_curve(t, points[6], points[7], points[8]).as_str());

    res
}

#[must_use]
pub fn make(
    origin: (i32, i32),
    t: &mut transform::Transform,
    gap: f32,
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    salts: &SaltMap,
    fill: &str,
) -> Piece {
    let mut res = Piece::new();

    let stroke = 0.004;

    res.add_string(svg::path_begin().as_str());
    res.add_string(
        svg::move_to(
            t,
            vector::Vector {
                x: origin.0 as f32 * (1.0 + gap),
                y: (origin.1 as f32).mul_add(1.0 + gap, 0.5),
            },
        )
        .as_str(),
    );

    t.operations.push(transform::Operation {
        kind: transform::Kind::Offset,
        v: vector::Vector { x: -0.5, y: -0.75 },
    });

    let oldops = t.operations.clone();
    for i in 0u16..4 {
        t.operations = oldops.clone();

        t.operations.push(transform::Operation {
            kind: transform::Kind::Rotate,
            v: vector::Vector {
                x: std::f32::consts::PI / 2.0 * f32::from(i),
                y: 0.0,
            },
        });

        t.operations.push(transform::Operation {
            kind: transform::Kind::Scale,
            v: vector::Vector { x: 0.5, y: 0.5 },
        });

        t.operations.push(transform::Operation {
            kind: transform::Kind::Offset,
            v: vector::Vector { x: 0.5, y: 0.5 },
        });

        t.operations.push(transform::Operation {
            kind: transform::Kind::Offset,
            v: vector::Vector {
                x: origin.0 as f32 * (0.5 + gap / 2.0),
                y: origin.1 as f32 * (0.5 + gap / 2.0),
            },
        });

        let s = transform::Transform {
            operations: t.operations.clone(),
        };

        let border = match i {
            0 => origin.1 == min_y,
            1 => origin.0 == max_x,
            2 => origin.1 == max_y,
            3 => origin.0 == min_x,
            _ => unreachable!(),
        };

        res.add(draw_side_variant(&s, origin.0, origin.1, i, border, salts));
    }

    res.add_string(svg::path_end(fill, "black", stroke).as_str());

    res
}
