//! The Commons categories of an item's image (P18), for items without a
//! category (P373). Often the image sits in a category made for the item
//! that nobody linked on Wikidata ("Saint Bartholomew church in Hegyeshalom"
//! for Q12354000). Nothing on Commons says whose a category is, and checks
//! (connected items, other items' P373, collections) still left one offer in
//! four wrong in Sopron, so the mapper picks. Asked only when an item is
//! opened: one cached request, nothing during the analysis.

use crate::wikidata::Sparql;
use anyhow::Result;

const API: &str = "https://commons.wikimedia.org/w/api.php";

/// The file's visible (non-hidden) categories, without "Category:".
pub fn image_categories(sparql: &Sparql, file: &str) -> Result<Vec<String>> {
    let title = format!("File:{file}");
    let r = sparql.mediawiki(
        API,
        &[("action", "query"), ("titles", title.as_str()), ("prop", "categories"), ("clshow", "!hidden"), ("cllimit", "max")],
    )?;
    Ok(r["query"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["categories"].as_array().into_iter().flatten())
        .filter_map(|c| c["title"].as_str())
        .map(|t| t.trim_start_matches("Category:").to_string())
        .collect())
}
