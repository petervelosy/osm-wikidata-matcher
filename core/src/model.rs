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
}

impl Feature {
    pub fn name(&self) -> Option<&str> {
        self.tags.get("name").map(|s| s.as_str())
    }

    pub fn is_street_relation(&self) -> bool {
        self.osm.t == OsmType::Relation && self.tags.get("type").map(|s| s.as_str()) == Some("street")
    }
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

/// The settlement (or other area) being worked on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Area {
    pub relation_id: i64,
    pub name: String,
    pub tags: Tags,
    pub outers: Vec<Vec<Coord>>,
    pub inners: Vec<Vec<Coord>>,
    pub bbox: BBox,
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
