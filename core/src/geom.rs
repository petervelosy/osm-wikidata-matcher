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

pub fn polyline_dist_m(line: &[Coord], p: Coord) -> f64 {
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

/// The strip within some distance of a route's lines. Each segment is filed
/// under every grid cell its buffered box touches, so a point needs only its
/// own cell: one lookup and a few segment distances, however long the route.
#[derive(Debug, Clone)]
pub struct Corridor {
    lines: Vec<Vec<Coord>>,
    /// Furthest distance asked about (radius plus slack).
    reach_m: f64,
    dlat: f64,
    dlon: f64,
    grid: std::collections::HashMap<(i32, i32), Vec<(u32, u32)>>,
}

impl Corridor {
    pub fn new(lines: &[Vec<Coord>], reach_m: f64) -> Corridor {
        let lat = bbox_of(lines.iter().flatten()).center()[1];
        // Cells about `reach_m` square; longitude cells sized for the route's
        // middle latitude and boxes padded for each segment's own.
        let dlat = reach_m / 111_320.0;
        let dlon = reach_m / (111_320.0 * lat.to_radians().cos().max(0.01));
        let mut c = Corridor { lines: lines.to_vec(), reach_m, dlat, dlon, grid: Default::default() };
        for (li, l) in lines.iter().enumerate() {
            let segs: Vec<(usize, Coord, Coord)> = match l.len() {
                0 => Vec::new(),
                1 => vec![(0, l[0], l[0])],
                _ => l.windows(2).enumerate().map(|(i, w)| (i, w[0], w[1])).collect(),
            };
            for (si, a, b) in segs {
                let bb = bbox_of([&a, &b]).buffered(reach_m);
                let (x0, y0) = c.cell([bb.min_lon, bb.min_lat]);
                let (x1, y1) = c.cell([bb.max_lon, bb.max_lat]);
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        c.grid.entry((x, y)).or_default().push((li as u32, si as u32));
                    }
                }
            }
        }
        c
    }

    fn cell(&self, p: Coord) -> (i32, i32) {
        ((p[0] / self.dlon).floor() as i32, (p[1] / self.dlat).floor() as i32)
    }

    /// Distance to the route if it is at most the corridor's reach.
    pub fn distance_m(&self, p: Coord) -> Option<f64> {
        let segs = self.grid.get(&self.cell(p))?;
        let d = segs
            .iter()
            .map(|&(li, si)| {
                let l = &self.lines[li as usize];
                let a = l[si as usize];
                seg_dist_m(p, a, *l.get(si as usize + 1).unwrap_or(&a))
            })
            .fold(f64::INFINITY, f64::min);
        (d <= self.reach_m).then_some(d)
    }

    /// Whether any part of the box may lie within reach (cells only, so
    /// it can say yes for a box just beyond).
    pub fn touches(&self, b: &BBox) -> bool {
        let (x0, y0) = self.cell([b.min_lon, b.min_lat]);
        let (x1, y1) = self.cell([b.max_lon, b.max_lat]);
        if ((x1 - x0 + 1) as i64) * ((y1 - y0 + 1) as i64) > self.grid.len() as i64 {
            return self.grid.keys().any(|&(x, y)| x >= x0 && x <= x1 && y >= y0 && y <= y1);
        }
        (x0..=x1).any(|x| (y0..=y1).any(|y| self.grid.contains_key(&(x, y))))
    }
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
    fn corridor_along_a_bent_route() {
        // 16.0,47.0 east to 16.1, then north to 47.1: about 7.6 km and 11 km.
        let c = Corridor::new(&[vec![[16.0, 47.0], [16.1, 47.0], [16.1, 47.1]]], 1000.0);
        let d = c.distance_m([16.05, 47.005]).unwrap();
        assert!((d - 556.0).abs() < 5.0, "{d}");
        assert!(c.distance_m([16.05, 47.01]).is_none(), "1.1 km off");
        assert!(c.distance_m([16.11, 47.05]).is_some(), "760 m east of the northern leg");
        assert!(c.distance_m([16.05, 47.05]).is_none(), "inside the bend, 3.8 km off");
        assert!(c.touches(&BBox { min_lon: 16.04, min_lat: 47.004, max_lon: 16.06, max_lat: 47.006 }));
        assert!(!c.touches(&BBox { min_lon: 17.0, min_lat: 48.0, max_lon: 17.1, max_lat: 48.1 }));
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
