// Which facts read from text can be added to Wikidata (§ 4.10). Kept apart from main.ts, which needs
// the page, so `npm test` can check it with Node alone.

/** The parts of a fact (core/src/facts.rs) these rules look at. */
export interface FactLike {
  kind: string;
  key: string | null;
  existing: string[];
  single: boolean;
  candidates: { qid: string; linked: boolean }[];
}

/** Wikidata has this value already: an item by its Q-id, a date by its year, decade or century
 *  (a less precise date is covered by a more precise one), a number or a name by itself. */
export function factPresent(f: FactLike, pick: string | null | undefined): boolean {
  const k = f.kind === "item" ? pick : f.key;
  return !!k && f.existing.includes(k);
}

/** One value is expected and Wikidata has another: shown beside it, still the mapper's call. */
export function factConflict(f: FactLike, pick: string | null | undefined): boolean {
  return f.single && f.existing.length > 0 && !factPresent(f, pick);
}

/** The item picked before the mapper chooses: one the item has already for this property (then the fact
 *  shows as on Wikidata), else the article's own link; never a search result. */
export function defaultPick(f: FactLike): string | null {
  if (f.kind !== "item") return null;
  return (f.candidates.find((c) => f.existing.includes(c.qid)) ?? f.candidates.find((c) => c.linked))?.qid ?? null;
}

/** The facts "Add N statements" adds: ticked, not added yet, not on Wikidata, an item picked. */
export function factsToAdd(
  facts: FactLike[],
  on: Set<number>,
  picks: Record<number, string | null>,
  added: Set<number>,
): number[] {
  return facts
    .map((_, i) => i)
    .filter((i) => on.has(i) && !added.has(i) && !factPresent(facts[i], picks[i]) && (facts[i].kind !== "item" || !!picks[i]));
}

/** Where an item stands in task 5: extended (statements added), nothing to add, or still to read, with an
 *  article or only a Commons text. */
export function factsRowState(
  decision: string | undefined,
  hasArticle: boolean,
): "extended" | "not_this" | "article" | "commons_only" {
  if (decision === "created") return "extended";
  if (decision === "rejected") return "not_this";
  return hasArticle ? "article" : "commons_only";
}

/** What the "Extended" decision records: property to the values added, kept across several adds. */
export function addedSummary(
  prev: Record<string, string>,
  chosen: { fact: { property: string; display: string; kind: string }; qid: string | null }[],
): Record<string, string> {
  const out = { ...prev };
  for (const c of chosen) {
    const v = c.fact.kind === "item" ? (c.qid ?? c.fact.display) : c.fact.display;
    const have = out[c.fact.property] ? out[c.fact.property].split("; ") : [];
    if (!have.includes(v)) have.push(v);
    out[c.fact.property] = have.join("; ");
  }
  return out;
}

/** Where a thing found in the area's articles stands in task 3: created; on Wikidata (found by the mapper, or
 *  its name, class and place say so); already mapped (an OSM object here carries its item); not an item; or to
 *  do: "check" when an item or a Commons category may be it, else "new_thing". A found item the mapper turned
 *  down ("not": its Q-id) leaves the find to do. */
export function findRowState(
  decision: { kind: string; tags: Record<string, string> } | undefined,
  f: { items: { qid?: string }[]; category: string | null; status?: string; item?: { qid: string } | null },
): "created" | "exists" | "on_osm" | "not_this" | "check" | "new_thing" {
  if (decision?.kind === "created") return decision.tags["how"] === "exists" ? "exists" : "created";
  const notIt = decision?.kind === "rejected" ? decision.tags["not"] : undefined;
  if (decision?.kind === "rejected" && !notIt) return "not_this";
  if (f.item && f.item.qid !== notIt) {
    if (f.status === "mapped") return "on_osm";
    if (f.status === "unlinked" || f.status === "on_wikidata") return "exists";
  }
  const maybe = notIt ? f.items.filter((c) => c.qid !== notIt) : f.items;
  return maybe.length || f.category ? "check" : "new_thing";
}

/** The item a find is, unless the mapper said it is not. */
export function findItem<T extends { qid: string }>(
  decision: { kind: string; tags: Record<string, string> } | undefined,
  f: { item?: T | null },
): T | null {
  return f.item && !(decision?.kind === "rejected" && decision.tags["not"] === f.item.qid) ? f.item : null;
}
