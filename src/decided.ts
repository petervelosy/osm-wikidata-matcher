// Which of the mapper's decisions a view shows. Kept apart from main.ts, which
// needs the page, so `npm test` can check it with Node alone.

/** The decision an item's row and detail show. An item saved earlier and since seen
 *  linked on OSM shows as linked, not as "Saved · Undo": the decision is history,
 *  and the item may still lack tags to add (10 December, the add-tags list showed
 *  every such object as saved). */
export function shownDecision<D extends { kind: string }>(d: D | undefined, status: string): D | undefined {
  return d && !(d.kind === "exported" && status === "linked") ? d : undefined;
}

/** How many links "Add N links" adds to an object that has the item already: the ticked
 *  tags it lacks. Counted again on every tick: the button once kept the count from when
 *  the item was opened, "Add 0 links" with wikipedia ticked (10 December). */
export function linksToAdd(choices: Record<string, { on: boolean }>, missing: string[]): number {
  return Object.entries(choices).filter(([k, c]) => c.on && missing.includes(k)).length;
}

/** The tags an item's linked objects still lack. Tags saved in this session are on the
 *  objects, though the analysis was made before: the upload put them there (10 December,
 *  artist:wikidata offered again on n14475877290 right after it was uploaded). */
export function stillMissing(missing: string[], d: { kind: string; tags: Record<string, string> } | undefined): string[] {
  return d?.kind === "exported" ? missing.filter((k) => !(k in d.tags)) : missing;
}
