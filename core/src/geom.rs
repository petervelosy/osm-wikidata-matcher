use crate::model::{BBox, Coord, Geometry};

const EARTH_R: f64 = 6_371_008.8;

pub fn haversine_m(a: Coord, b: Coord) -> f64 {
    let (la1, la2) = (a[1].to_radians(), b[1].to_radians());
    let dla = la2 - la1;
    let dlo = (b[0] - a[0]).to_radians();
    let h = (dla / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlo / 2.0).sin().powi(2);
    2.0 * EARTH_R * h.sqrt().asin()
}

/// Projects to local metres around `origin` (equirectangular, fine at town scale).
fn local(origin: Coord, c: Coord) -> (f64, f64) {
    let k = origin[1].to_radians().cos();
    (
        (c[0] - origin[0]).to_radians() * EARTH_R * k,
        (c[1] - origin[1]).to_radians() * EARTH_R,
    )
}

fn seg_dist_m(p: Coord, a: Coord, b: Coord) -> f64 {
    let (ax, ay) = local(p, a);
    let (bx, by) = local(p, b);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0) };
    let (x, y) = (ax + t * dx, ay + t * dy);
    (x * x + y * y).sqrt()
}

pub fn ring_contains(ring: &[Coord], p: Coord) -> bool {
    let mut inside = false;
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (ring[i][0], ring[i][1]);
        let (xj, yj) = (ring[j][0], ring[j][1]);
        if (yi > p[1]) != (yj > p[1]) && p[0] < (xj - xi) * (p[1] - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn polygon_contains(outers: &[Vec<Coord>], inners: &[Vec<Coord>], p: Coord) -> bool {
    outers.iter().any(|r| ring_contains(r, p)) && !inners.iter().any(|r| ring_contains(r, p))
}

fn polyline_dist_m(line: &[Coord], p: Coord) -> f64 {
    match line.len() {
        0 => f64::INFINITY,
        1 => haversine_m(p, line[0]),
        _ => line.windows(2).map(|w| seg_dist_m(p, w[0], w[1])).fold(f64::INFINITY, f64::min),
    }
}

/// Distance in metres from a point to a geometry; 0 when inside a polygon.
pub fn distance_m(g: &Geometry, p: Coord) -> f64 {
    match g {
        Geometry::Point(c) => haversine_m(*c, p),
        Geometry::Line(l) => polyline_dist_m(l, p),
        Geometry::Lines(ls) => ls.iter().map(|l| polyline_dist_m(l, p)).fold(f64::INFINITY, f64::min),
        Geometry::Polygon(rings) => {
            if rings.iter().any(|r| ring_contains(r, p)) {
                0.0
            } else {
                rings.iter().map(|r| polyline_dist_m(r, p)).fold(f64::INFINITY, f64::min)
            }
        }
    }
}

pub fn bbox_of<'a>(coords: impl IntoIterator<Item = &'a Coord>) -> BBox {
    let mut b = BBox::empty();
    for c in coords {
        b.extend(*c);
    }
    b
}

/// Polygon centroid of the largest ring, or the bbox centre for lines.
pub fn center_of(g: &Geometry) -> Coord {
    match g {
        Geometry::Point(c) => *c,
        Geometry::Line(l) => {
            if l.is_empty() {
                [0.0, 0.0]
            } else {
                l[l.len() / 2]
            }
        }
        Geometry::Lines(ls) => bbox_of(ls.iter().flatten()).center(),
        Geometry::Polygon(rings) => {
            let ring = rings
                .iter()
                .max_by(|a, b| ring_area(a).abs().total_cmp(&ring_area(b).abs()));
            match ring {
                Some(r) => ring_centroid(r).unwrap_or_else(|| bbox_of(r.iter()).center()),
                None => [0.0, 0.0],
            }
        }
    }
}

fn ring_area(r: &[Coord]) -> f64 {
    let mut a = 0.0;
    for w in r.windows(2) {
        a += w[0][0] * w[1][1] - w[1][0] * w[0][1];
    }
    a / 2.0
}

fn ring_centroid(r: &[Coord]) -> Option<Coord> {
    let a = ring_area(r);
    if a.abs() < 1e-14 {
        return None;
    }
    let (mut cx, mut cy) = (0.0, 0.0);
    for w in r.windows(2) {
        let f = w[0][0] * w[1][1] - w[1][0] * w[0][1];
        cx += (w[0][0] + w[1][0]) * f;
        cy += (w[0][1] + w[1][1]) * f;
    }
    Some([cx / (6.0 * a), cy / (6.0 * a)])
}

/// Joins way segments (node id + coord lists) into closed rings.
/// Returns (rings, leftover open lines).
pub fn assemble_rings(mut parts: Vec<Vec<(i64, Coord)>>) -> (Vec<Vec<Coord>>, Vec<Vec<Coord>>) {
    parts.retain(|p| p.len() >= 2);
    let mut rings = Vec::new();
    let mut open = Vec::new();
    while let Some(mut cur) = parts.pop() {
        loop {
            if cur.first().map(|c| c.0) == cur.last().map(|c| c.0) && cur.len() >= 4 {
                rings.push(cur.iter().map(|c| c.1).collect());
                break;
            }
            let end = cur.last().unwrap().0;
            let start = cur.first().unwrap().0;
            let found = parts.iter().position(|p| {
                let (a, b) = (p.first().unwrap().0, p.last().unwrap().0);
                a == end || b == end || a == start || b == start
            });
            match found {
                None => {
                    open.push(cur.iter().map(|c| c.1).collect());
                    break;
                }
                Some(i) => {
                    let mut p = parts.swap_remove(i);
                    let (a, b) = (p.first().unwrap().0, p.last().unwrap().0);
                    if a == end {
                        cur.extend(p.into_iter().skip(1));
                    } else if b == end {
                        p.reverse();
                        cur.extend(p.into_iter().skip(1));
                    } else if b == start {
                        p.extend(cur.into_iter().skip(1));
                        cur = p;
                    } else {
                        p.reverse();
                        p.extend(cur.into_iter().skip(1));
                        cur = p;
                    }
                }
            }
        }
    }
    (rings, open)
}

/// Drops vertices so a ring or line has at most `max` points (display only).
pub fn thin(coords: &[Coord], max: usize) -> Vec<Coord> {
    if coords.len() <= max || max < 3 {
        return coords.to_vec();
    }
    let step = coords.len() as f64 / (max - 1) as f64;
    let mut out: Vec<Coord> = (0..max - 1).map(|i| coords[(i as f64 * step) as usize]).collect();
    out.push(*coords.last().unwrap());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_two_halves_into_ring() {
        let a = vec![(1, [0.0, 0.0]), (2, [1.0, 0.0]), (3, [1.0, 1.0])];
        let b = vec![(1, [0.0, 0.0]), (4, [0.0, 1.0]), (3, [1.0, 1.0])];
        let (rings, open) = assemble_rings(vec![a, b]);
        assert_eq!(rings.len(), 1);
        assert!(open.is_empty());
        assert_eq!(rings[0].len(), 5);
        assert!(ring_contains(&rings[0], [0.5, 0.5]));
        assert!(!ring_contains(&rings[0], [1.5, 0.5]));
    }

    #[test]
    fn distance_to_square_edge() {
        let sq = Geometry::Polygon(vec![vec![
            [16.0, 47.0],
            [16.001, 47.0],
            [16.001, 47.001],
            [16.0, 47.001],
            [16.0, 47.0],
        ]]);
        assert_eq!(distance_m(&sq, [16.0005, 47.0005]), 0.0);
        let d = distance_m(&sq, [16.0005, 47.002]);
        assert!((d - 111.2).abs() < 2.0, "{d}");
    }
}
