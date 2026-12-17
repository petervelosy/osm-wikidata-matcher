use unicode_normalization::UnicodeNormalization;

/// Lowercase, strip accents, and keep only letters and digits separated by single spaces.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)) {
        let c = match c {
            'ß' => 's',
            'ø' => 'o',
            'đ' => 'd',
            'ł' => 'l',
            c => c,
        };
        if c.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.extend(c.to_lowercase());
        } else {
            space = true;
        }
    }
    out
}

/// Scores name pairs, weighting words by how rare they are in the area:
/// "Soproni Múzeum" vs "Soproni Evangélikus Múzeum, Levéltár és Könyvtár"
/// shares only the common words, so it scores low.
#[derive(Default)]
pub struct NameScorer {
    df: std::collections::HashMap<String, u32>,
    docs: u32,
}

impl NameScorer {
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut s = NameScorer::default();
        for n in names {
            s.docs += 1;
            let mut toks: Vec<String> = normalize(n).split(' ').map(String::from).collect();
            toks.sort();
            toks.dedup();
            for t in toks {
                *s.df.entry(t).or_default() += 1;
            }
        }
        s
    }

    /// Number of names a word occurs in.
    pub fn df(&self, t: &str) -> u32 {
        self.df.get(t).copied().unwrap_or(0)
    }

    pub fn docs(&self) -> u32 {
        self.docs
    }

    fn idf(&self, t: &str) -> f64 {
        let df = self.df.get(t).copied().unwrap_or(0) as f64;
        ((self.docs as f64 + 1.0) / (df + 1.0)).ln() + 1.0
    }

    /// Similarity in 0..=1 between two names.
    pub fn similarity(&self, a: &str, b: &str) -> f64 {
        let (a, b) = (normalize(a), normalize(b));
        if a.is_empty() || b.is_empty() {
            return 0.0;
        }
        if a == b {
            return 1.0;
        }
        if a.replace(' ', "") == b.replace(' ', "") {
            return 0.97;
        }
        let ta: Vec<&str> = a.split(' ').collect();
        let tb: Vec<&str> = b.split(' ').collect();
        let weight = |ts: &[&str]| ts.iter().map(|t| self.idf(t)).sum::<f64>();
        // A word counts as shared when it is equal or a near spelling variant.
        let shared = |x: &[&str], y: &[&str]| {
            x.iter()
                .filter(|t| y.iter().any(|u| u == *t || (t.len() > 4 && strsim::jaro_winkler(t, u) > 0.93)))
                .map(|t| self.idf(t))
                .sum::<f64>()
        };
        let dice = (shared(&ta, &tb) + shared(&tb, &ta)) / (weight(&ta) + weight(&tb));
        let jw = strsim::jaro_winkler(&a, &b);
        dice.max(if jw > 0.9 { jw * 0.9 } else { 0.0 }).min(0.96)
    }
}

/// Similarity with every word weighted equally (no area statistics).
pub fn name_similarity(a: &str, b: &str) -> f64 {
    NameScorer::default().similarity(a, b)
}

/// Similarity by whole words only: the share of words the two names have in
/// common (a near spelling counts), without `name_similarity`'s spelling
/// score over the whole string, which rates any two names starting alike as
/// close ("Karancs út" and "Karancs szálló").
pub fn word_similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    if a.replace(' ', "") == b.replace(' ', "") {
        return 0.97;
    }
    let ta: Vec<&str> = a.split(' ').collect();
    let tb: Vec<&str> = b.split(' ').collect();
    let near = |t: &str, u: &str| t == u || (t.chars().count() > 4 && u.chars().count() > 4 && strsim::jaro_winkler(t, u) > 0.93);
    let shared = |x: &[&str], y: &[&str]| x.iter().filter(|t| y.iter().any(|u| near(t, u))).count();
    ((shared(&ta, &tb) + shared(&tb, &ta)) as f64 / (ta.len() + tb.len()) as f64).min(0.96)
}

/// `words` (normalized) stand in `text` (normalized) one after the other,
/// each at the start of a word there: inflection only adds to a word's end
/// ("gótikus stílus" in "gótikus stílusban"), and "őz" is not in "József".
pub fn words_in(words: &str, text: &str) -> bool {
    let w: Vec<&str> = words.split(' ').filter(|x| !x.is_empty()).collect();
    let t: Vec<&str> = text.split(' ').collect();
    !w.is_empty() && t.windows(w.len()).any(|win| win.iter().zip(&w).all(|(x, y)| x.starts_with(y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize("Szent Mihály-templom"), "szent mihaly templom");
        assert_eq!(normalize("  Tűztorony! "), "tuztorony");
        assert_eq!(normalize("Straße"), "strase");
    }

    #[test]
    fn similarity() {
        assert_eq!(name_similarity("Tűztorony", "tűztorony"), 1.0);
        assert!(name_similarity("Szent Mihály-templom", "Szent Mihály templom (Sopron)") > 0.8);
        assert!(name_similarity("Kecske-templom", "Kecsketemplom") > 0.9);
        assert!(name_similarity("Storno-ház", "Fabricius-ház") < 0.7);
        assert!(name_similarity("Nepomuki Szent János-szobor", "Nepomuki Szent János") > 0.8);
    }

    #[test]
    fn whole_words_only() {
        assert!(word_similarity("Karancs szálló", "Karancs út") < 0.8);
        assert!(word_similarity("Medves-fennsík", "Medves laposa") < 0.8);
        assert!(word_similarity("Magyar Géza építész", "Magyar Géza") >= 0.8);
        assert!(word_similarity("Kecske-templom", "Kecsketemplom") > 0.9);
        assert!(words_in("gotikus stilus", "1340 kozott gotikus stilusban epitettek"));
        assert!(!words_in("oz", "az egykori jozsef lejtosakna"));
    }

    #[test]
    fn common_words_weigh_less() {
        let mut names = vec!["Soproni Múzeum", "Soproni Evangélikus Múzeum, Levéltár és Könyvtár"];
        let filler: Vec<String> = (0..40).map(|i| format!("Soproni {i} Múzeum és")).collect();
        names.extend(filler.iter().map(|s| s.as_str()));
        let sc = NameScorer::new(names);
        assert!(sc.similarity("Soproni Múzeum", "Soproni Evangélikus Múzeum, Levéltár és Könyvtár") < 0.4);
        assert!(sc.similarity("Hotel Palatinus", "Palatinus") > 0.5);
    }
}
