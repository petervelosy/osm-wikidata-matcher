//! The words each language uses around a person's name: street words, museum
//! words, particles (`names.json`). The app's Rules table shows the same file,
//! and its examples are tests.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Example {
    /// street, museum, other (a statue, a church) or borrowed (names a street).
    pub kind: String,
    pub name: String,
    /// The person looked up; empty for none. Not given for borrowed names.
    #[serde(default)]
    pub person: Option<String>,
    /// Looked up as a surname, so never sure.
    #[serde(default)]
    pub surname: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Language {
    pub code: String,
    pub name: String,
    /// End a street name: "Petőfi Sándor utca".
    pub street_after: Vec<String>,
    /// Begin a street name: "Rue Victor Hugo".
    pub street_before: Vec<String>,
    /// Between a leading street word and the person: "Calle de Miguel de Cervantes".
    pub street_particles: Vec<String>,
    /// Glued to the name: "Goethestraße".
    pub glued: Vec<String>,
    /// Take the name in the genitive: "Strindbergsgatan".
    pub genitive: Vec<String>,
    /// Mark a street in another object's name, whose person is the street's namesake.
    pub road_words: Vec<String>,
    pub glued_road_words: Vec<String>,
    pub street_adjectives: Vec<String>,
    /// A museum about a person: "Varga Imre Gyűjtemény".
    pub museum_words: Vec<String>,
    /// Make a single word after them a place or a thing: "Museo del Prado".
    pub museum_particles: Vec<String>,
    /// Say nothing about a museum's subject: "national", "and".
    pub museum_fillers: Vec<String>,
    /// Lowercase words inside a person's name: "Charles de Gaulle".
    pub name_particles: Vec<String>,
    /// Rolling stock class words: "MÁV 424 sorozat", "Baureihe 52".
    pub class_after: Vec<String>,
    pub class_before: Vec<String>,
    /// Begin the name of a thing that no longer serves: "Az egykori Karancs
    /// Szálló". Names are also compared without them.
    pub former_words: Vec<String>,
    pub examples: Vec<Example>,
}

#[derive(Deserialize)]
struct File {
    languages: Vec<Language>,
}

/// Every language's words together, as the matcher uses them.
pub struct Words {
    pub street_after: HashSet<String>,
    pub street_before: HashSet<String>,
    pub street_particles: HashSet<String>,
    /// Longest first, so the longest glued word is cut off.
    pub glued: Vec<String>,
    pub genitive: HashSet<String>,
    pub road_words: HashSet<String>,
    pub glued_road_words: Vec<String>,
    pub street_adjectives: HashSet<String>,
    pub museum_words: HashSet<String>,
    pub museum_particles: HashSet<String>,
    pub museum_fillers: HashSet<String>,
    pub name_particles: HashSet<String>,
    pub class_after: Vec<String>,
    pub class_before: Vec<String>,
    /// Normalized, longest first.
    pub former_words: Vec<String>,
}

pub fn languages() -> &'static [Language] {
    static L: OnceLock<Vec<Language>> = OnceLock::new();
    L.get_or_init(|| {
        serde_json::from_str::<File>(include_str!("names.json")).expect("names.json").languages
    })
}

pub fn words() -> &'static Words {
    static W: OnceLock<Words> = OnceLock::new();
    W.get_or_init(|| {
        let set = |f: fn(&Language) -> &Vec<String>| -> HashSet<String> {
            languages().iter().flat_map(|l| f(l).iter().cloned()).collect()
        };
        let list = |f: fn(&Language) -> &Vec<String>| -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            for w in languages().iter().flat_map(|l| f(l).iter()) {
                if !out.contains(w) {
                    out.push(w.clone());
                }
            }
            out
        };
        let mut glued = list(|l| &l.glued);
        glued.sort_by_key(|g| std::cmp::Reverse(g.len()));
        let mut former_words: Vec<String> = list(|l| &l.former_words).iter().map(|w| crate::text::normalize(w)).collect();
        former_words.sort_by_key(|g| std::cmp::Reverse(g.len()));
        Words {
            street_after: set(|l| &l.street_after),
            street_before: set(|l| &l.street_before),
            street_particles: set(|l| &l.street_particles),
            glued,
            genitive: set(|l| &l.genitive),
            road_words: set(|l| &l.road_words),
            glued_road_words: list(|l| &l.glued_road_words),
            street_adjectives: set(|l| &l.street_adjectives),
            museum_words: set(|l| &l.museum_words),
            museum_particles: set(|l| &l.museum_particles),
            museum_fillers: set(|l| &l.museum_fillers),
            name_particles: set(|l| &l.name_particles),
            class_after: list(|l| &l.class_after),
            class_before: list(|l| &l.class_before),
            former_words,
        }
    })
}

/// The name without a leading "former" ("Az egykori Karancs Szálló" →
/// "karancs szallo", normalized); None when it has none or nothing follows.
pub fn without_former(name: &str) -> Option<String> {
    let n = crate::text::normalize(name);
    words().former_words.iter().find_map(|w| {
        n.strip_prefix(w.as_str()).and_then(|r| r.strip_prefix(' ')).filter(|r| !r.is_empty()).map(String::from)
    })
}
