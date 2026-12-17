use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub type Tags = BTreeMap<String, String>;

/// A coordinate as (lon, lat) in degrees.
pub type Coord = [f64; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OsmType {
    Node,
    Way,
    Relation,
}

impl OsmType {
    pub fn letter(self) -> char {
        match self {
            OsmType::Node => 'n',
            OsmType::Way => 'w',
            OsmType::Relation => 'r',
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            OsmType::Node => "node",
            OsmType::Way => "way",
            OsmType::Relation => "relation",
        }
    }
}

/// An OSM element reference, serialised as "n123", "w45", "r6".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OsmRef {
    pub t: OsmType,
    pub id: i64,
}

impl OsmRef {
    pub fn node(id: i64) -> Self {
        OsmRef { t: OsmType::Node, id }
    }
    pub fn way(id: i64) -> Self {
        OsmRef { t: OsmType::Way, id }
    }
    pub fn relation(id: i64) -> Self {
        OsmRef { t: OsmType::Relation, id }
    }
    pub fn url(&self) -> String {
        format!("https://www.openstreetmap.org/{}/{}", self.t.name(), self.id)
    }
}

impl fmt::Display for OsmRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.t.letter(), self.id)
    }
}

impl std::str::FromStr for OsmRef {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        let s = s.trim();
        let (t, rest) = s.split_at(1);
        let t = match t {
            "n" | "N" => OsmType::Node,
            "w" | "W" => OsmType::Way,
            "r" | "R" => OsmType::Relation,
            _ => anyhow::bail!("bad OSM reference {s:?}"),
        };
        Ok(OsmRef { t, id: rest.parse()? })
    }
}

impl Serialize for OsmRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for OsmRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct BBox {
    pub min_lon: f64,
    pub min_lat: f64,
    pub max_lon: f64,
    pub max_lat: f64,
}

impl BBox {
    pub fn empty() -> Self {
        BBox { min_lon: f64::MAX, min_lat: f64::MAX, max_lon: f64::MIN, max_lat: f64::MIN }
    }
    pub fn extend(&mut self, c: Coord) {
        self.min_lon = self.min_lon.min(c[0]);
        self.min_lat = self.min_lat.min(c[1]);
        self.max_lon = self.max_lon.max(c[0]);
        self.max_lat = self.max_lat.max(c[1]);
    }
    pub fn is_empty(&self) -> bool {
        self.min_lon > self.max_lon
    }
    pub fn contains(&self, c: Coord) -> bool {
        c[0] >= self.min_lon && c[0] <= self.max_lon && c[1] >= self.min_lat && c[1] <= self.max_lat
    }
    pub fn center(&self) -> Coord {
        [(self.min_lon + self.max_lon) / 2.0, (self.min_lat + self.max_lat) / 2.0]
    }
    /// Grows the box by roughly `meters` on every side.
    pub fn buffered(&self, meters: f64) -> BBox {
        let dlat = meters / 111_320.0;
        let lat = self.center()[1].to_radians().cos().max(0.01);
        let dlon = meters / (111_320.0 * lat);
        BBox {
            min_lon: self.min_lon - dlon,
            min_lat: self.min_lat - dlat,
            max_lon: self.max_lon + dlon,
            max_lat: self.max_lat + dlat,
        }
    }
}

/// A settlement or district mapped only as a node: no boundary of its own
/// carries its name or item (Keflavík, n2876969801, lies in Reykjanesbær,
/// r8467955). It is found by the area search, and the smallest administrative
/// boundary around it is analysed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaceInfo {
    /// The node's id.
    pub id: i64,
    pub name: String,
    /// city, town, village, suburb, quarter or hamlet.
    pub place: String,
    pub wikidata: Option<String>,
    #[serde(default)]
    pub other_names: Vec<String>,
    pub coord: Coord,
}

/// An administrative (or place) boundary relation found in the extract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundaryInfo {
    pub id: i64,
    pub name: String,
    pub admin_level: Option<String>,
    pub boundary: Option<String>,
    pub place: Option<String>,
    pub wikidata: Option<String>,
    pub name_en: Option<String>,
    /// Other names to search by: alt_name, short_name, official_name and
    /// name:xx ("Józsefváros" is the alt_name of "VIII. kerület").
    #[serde(default)]
    pub other_names: Vec<String>,
    /// The route's kind (hiking, bicycle …) when this is a route, not an area.
    #[serde(default)]
    pub route: Option<String>,
}

/// Geometry of a feature, simplified enough for display and distance checks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "coords", rename_all = "lowercase")]
pub enum Geometry {
    Point(Coord),
    Line(Vec<Coord>),
    /// Outer rings first; holes are not kept, they rarely matter for matching.
    Polygon(Vec<Vec<Coord>>),
    /// Loose parts that could not be assembled into rings (incomplete relations).
    Lines(Vec<Vec<Coord>>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Feature {
    pub osm: OsmRef,
    pub tags: Tags,
    pub center: Coord,
    pub bbox: BBox,
    pub geom: Geometry,
    /// First and last node of a way, used to chain street segments.
    #[serde(skip)]
    pub ends: Option<(i64, i64)>,
    /// The ways of a street relation (type=street). The Hungarian community
    /// maps whole streets so: the relation carries the street's tags, its
    /// ways are left alone.
    #[serde(skip)]
    pub street_ways: Vec<i64>,
    /// The main stream of a waterway relation (type=waterway, roles
    /// main_stream or none). The waterway's wikidata belongs on the relation
    /// only (OSM wiki, Relation:waterway); side streams are other branches.
    #[serde(skip)]
    pub stream_ways: Vec<i64>,
    /// The routes of a route_master, which the line's item goes on.
    #[serde(skip)]
    pub routes: Vec<i64>,
}

impl Feature {
    pub fn name(&self) -> Option<&str> {
        self.tags.get("name").map(|s| s.as_str())
    }

    /// The ways a street or waterway relation stands for.
    pub fn whole_ways(&self) -> &[i64] {
        if self.street_ways.is_empty() { &self.stream_ways } else { &self.street_ways }
    }

    pub fn is_street_relation(&self) -> bool {
        self.osm.t == OsmType::Relation && self.tags.get("type").map(|s| s.as_str()) == Some("street")
    }
}

/// Way -> the relation (index into `features`) that stands for it: a street
/// relation for its ways, a waterway relation for its main stream. Such a way
/// gives way to its relation as a candidate (Kövecses-patak, Pásztó: ten ways
/// and r15569387 tied, the ways first; Peter, 14 December). A main-stream way
/// named otherwise than its relation keeps its own place.
pub fn whole_relations(features: &[Feature]) -> std::collections::HashMap<OsmRef, usize> {
    let by: std::collections::HashMap<OsmRef, &Feature> = features.iter().map(|f| (f.osm, f)).collect();
    let mut out = street_relations(features);
    for (i, f) in features.iter().enumerate() {
        for &w in &f.stream_ways {
            let r = OsmRef::way(w);
            let own = by.get(&r).and_then(|w| w.name());
            if own.is_none() || own == f.name() {
                out.entry(r).or_insert(i);
            }
        }
    }
    out
}

/// Way -> the street relation (index into `features`) it belongs to.
pub fn street_relations(features: &[Feature]) -> std::collections::HashMap<OsmRef, usize> {
    let mut out = std::collections::HashMap::new();
    for (i, f) in features.iter().enumerate() {
        for &w in &f.street_ways {
            out.entry(OsmRef::way(w)).or_insert(i);
        }
    }
    out
}

/// The settlement (or other area) being worked on, or the strip along a
/// route: then `outers` is empty and `route` holds the route's lines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Area {
    pub relation_id: i64,
    pub name: String,
    pub tags: Tags,
    pub outers: Vec<Vec<Coord>>,
    pub inners: Vec<Vec<Coord>>,
    pub bbox: BBox,
    #[serde(default)]
    pub route: Vec<Vec<Coord>>,
    /// How far from the route counts as on it.
    #[serde(default)]
    pub radius_m: f64,
    #[serde(skip)]
    corridor: std::sync::OnceLock<crate::geom::Corridor>,
}

/// The most anything asks beyond a route's strip (GeoNames points).
pub const ROUTE_SLACK_M: f64 = 1500.0;

impl Area {
    pub fn boundary(relation_id: i64, name: String, tags: Tags, outers: Vec<Vec<Coord>>, inners: Vec<Vec<Coord>>) -> Area {
        let bbox = crate::geom::bbox_of(outers.iter().flatten());
        Area { relation_id, name, tags, outers, inners, bbox, route: Vec::new(), radius_m: 0.0, corridor: Default::default() }
    }

    /// `bbox` covers the strip, not only the lines.
    pub fn along(relation_id: i64, name: String, tags: Tags, route: Vec<Vec<Coord>>, radius_m: f64) -> Area {
        let bbox = crate::geom::bbox_of(route.iter().flatten()).buffered(radius_m);
        Area { relation_id, name, tags, outers: Vec::new(), inners: Vec::new(), bbox, route, radius_m, corridor: Default::default() }
    }

    pub fn is_route(&self) -> bool {
        !self.route.is_empty()
    }

    fn corridor(&self) -> &crate::geom::Corridor {
        self.corridor.get_or_init(|| crate::geom::Corridor::new(&self.route, self.radius_m + ROUTE_SLACK_M))
    }

    pub fn contains(&self, c: Coord) -> bool {
        self.within(c, 0.0)
    }

    /// Inside, or at most `slack_m` outside (up to ROUTE_SLACK_M on a route).
    pub fn within(&self, c: Coord, slack_m: f64) -> bool {
        if self.is_route() {
            return self.corridor().distance_m(c).is_some_and(|d| d <= self.radius_m + slack_m);
        }
        if crate::geom::polygon_contains(&self.outers, &self.inners, c) {
            return true;
        }
        slack_m > 0.0 && self.outers.iter().any(|r| crate::geom::polyline_dist_m(r, c) <= slack_m)
    }

    /// Whether the box may hold something of the area (always for a boundary).
    pub fn touches(&self, b: &BBox) -> bool {
        !self.is_route() || self.corridor().touches(b)
    }

    /// Boxes covering the area for services that search by box: one for a
    /// boundary; for a route, the cells of `dlat` x `dlon` degrees it
    /// passes, each row's run of cells merged.
    pub fn boxes(&self, dlat: f64, dlon: f64) -> Vec<BBox> {
        let b = self.bbox;
        if !self.is_route() {
            return vec![b];
        }
        let mut out = Vec::new();
        let mut lat = b.min_lat;
        while lat < b.max_lat {
            let top = (lat + dlat).min(b.max_lat);
            let mut run: Option<BBox> = None;
            let mut lon = b.min_lon;
            while lon < b.max_lon {
                let cell = BBox { min_lat: lat, min_lon: lon, max_lat: top, max_lon: (lon + dlon).min(b.max_lon) };
                if self.touches(&cell) {
                    match &mut run {
                        Some(r) => r.max_lon = cell.max_lon,
                        None => run = Some(cell),
                    }
                } else if let Some(r) = run.take() {
                    out.push(r);
                }
                lon += dlon;
            }
            out.extend(run);
            lat += dlat;
        }
        out
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub stage: String,
    pub fraction: Option<f32>,
}

pub type ProgressFn<'a> = &'a (dyn Fn(Progress) + Sync);

pub fn report(p: ProgressFn, stage: &str, fraction: Option<f32>) {
    p(Progress { stage: stage.to_string(), fraction });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(osm: OsmRef, tags: &[(&str, &str)], stream_ways: Vec<i64>) -> Feature {
        Feature {
            osm,
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            center: [19.69, 47.91],
            bbox: BBox::empty(),
            geom: Geometry::Point([19.69, 47.91]),
            ends: None,
            street_ways: Vec::new(),
            stream_ways,
            routes: Vec::new(),
        }
    }

    /// Kövecses-patak, Pásztó: its ways give way to r15569387; a main-stream
    /// way named otherwise keeps its own place.
    #[test]
    fn a_waterway_relation_stands_for_its_main_stream() {
        let fs = vec![
            feature(OsmRef::way(1), &[("waterway", "stream"), ("name", "Kövicses-patak")], vec![]),
            feature(OsmRef::way(2), &[("waterway", "stream")], vec![]),
            feature(OsmRef::way(3), &[("waterway", "stream"), ("name", "Malom-árok")], vec![]),
            feature(OsmRef::relation(9), &[("type", "waterway"), ("waterway", "stream"), ("name", "Kövicses-patak")], vec![1, 2, 3]),
        ];
        let of = whole_relations(&fs);
        assert_eq!(of.get(&OsmRef::way(1)), Some(&3));
        assert_eq!(of.get(&OsmRef::way(2)), Some(&3));
        assert_eq!(of.get(&OsmRef::way(3)), None);
    }
}
