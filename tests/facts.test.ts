import { test } from "node:test";
import assert from "node:assert/strict";
import { defaultPick, factConflict, factPresent, factsToAdd, type FactLike } from "../src/facts.ts";

const architect: FactLike = {
  kind: "item",
  key: null,
  existing: ["Q1"],
  single: false,
  candidates: [
    { qid: "Q2", linked: false },
    { qid: "Q3", linked: true },
  ],
};
const built: FactLike = { kind: "time", key: "y:1892", existing: ["c:19", "d:1890", "y:1892"], single: true, candidates: [] };
const height: FactLike = { kind: "quantity", key: "q:58", existing: ["q:60"], single: true, candidates: [] };
const name: FactLike = { kind: "text", key: "s:varostorony", existing: [], single: false, candidates: [] };

test("an item value is on Wikidata only as the item picked", () => {
  assert.equal(factPresent(architect, "Q1"), true);
  assert.equal(factPresent(architect, "Q2"), false);
  assert.equal(factPresent(architect, null), false);
});

test("a date Wikidata has, or a less precise one it covers, is not offered", () => {
  assert.equal(factPresent(built, null), true);
  assert.equal(factPresent({ ...built, key: "c:19" }, null), true);
  assert.equal(factPresent({ ...built, key: "y:1893" }, null), false);
});

test("a different single value is a conflict, shown but still the mapper's call", () => {
  assert.equal(factConflict(height, null), true);
  assert.equal(factConflict(built, null), false);
  assert.equal(factConflict(name, null), false);
});

test("only the article's own link is picked before the mapper chooses", () => {
  assert.equal(defaultPick(architect), "Q3");
  assert.equal(defaultPick({ ...architect, candidates: [{ qid: "Q2", linked: false }] }), null);
  assert.equal(defaultPick(height), null);
});

test("nothing is added that is not ticked, has no item picked, is on Wikidata or was added", () => {
  const facts = [architect, built, height, name, { ...architect, existing: [] }];
  const picks: Record<number, string | null> = { 0: "Q3", 4: null };
  // Nothing ticked: nothing added.
  assert.deepEqual(factsToAdd(facts, new Set(), picks, new Set()), []);
  // Ticked: the date is on Wikidata, the last has no item picked.
  assert.deepEqual(factsToAdd(facts, new Set([0, 1, 2, 3, 4]), picks, new Set()), [0, 2, 3]);
  // Added in this session: not again.
  assert.deepEqual(factsToAdd(facts, new Set([0, 1, 2, 3, 4]), picks, new Set([0, 3])), [2]);
});

import { addedSummary, factsRowState } from "../src/facts.ts";

test("task 5: extended, nothing to add, or still to read by what there is to read", () => {
  assert.equal(factsRowState("created", true), "extended");
  assert.equal(factsRowState("rejected", false), "not_this");
  assert.equal(factsRowState(undefined, true), "article");
  assert.equal(factsRowState(undefined, false), "commons_only");
});

test("what was added is kept across several adds, items by their Q-id", () => {
  const first = addedSummary({}, [
    { fact: { property: "P84", display: "Ybl Miklós", kind: "item" }, qid: "Q123" },
    { fact: { property: "P571", display: "1892", kind: "time" }, qid: null },
  ]);
  assert.deepEqual(first, { P84: "Q123", P571: "1892" });
  const again = addedSummary(first, [
    { fact: { property: "P84", display: "Hauszmann Alajos", kind: "item" }, qid: "Q456" },
    { fact: { property: "P571", display: "1892", kind: "time" }, qid: null },
  ]);
  assert.deepEqual(again, { P84: "Q123; Q456", P571: "1892" });
});

import { findItem, findRowState } from "../src/facts.ts";

test("task 3: a find that may exist is checked first; made, existing and turned-down ones are done", () => {
  const free = { items: [], category: null };
  assert.equal(findRowState(undefined, free), "new_thing");
  assert.equal(findRowState(undefined, { items: [{}], category: null }), "check");
  assert.equal(findRowState(undefined, { items: [], category: "Statue of X (Town)" }), "check");
  assert.equal(findRowState({ kind: "created", tags: { wikidata: "Q1", how: "made" } }, free), "created");
  assert.equal(findRowState({ kind: "created", tags: { wikidata: "Q1", how: "exists" } }, free), "exists");
  assert.equal(findRowState({ kind: "rejected", tags: {} }, free), "not_this");
});

test("task 3: a find whose item is known is done: mapped when OSM carries it; the mapper may turn the item down", () => {
  const item = { qid: "Q22071289" };
  assert.equal(findRowState(undefined, { items: [], category: null, item, status: "mapped" }), "on_osm");
  assert.equal(findRowState(undefined, { items: [], category: null, item, status: "unlinked" }), "exists");
  assert.equal(findRowState(undefined, { items: [], category: null, item, status: "on_wikidata" }), "exists");
  const notIt = { kind: "rejected", tags: { not: "Q22071289" } };
  assert.equal(findRowState(notIt, { items: [], category: null, item, status: "mapped" }), "new_thing");
  assert.equal(findRowState(notIt, { items: [{ qid: "Q2" }], category: null, item, status: "mapped" }), "check");
  assert.equal(findItem(notIt, { item }), null);
  assert.equal(findItem(undefined, { item }), item);
});

test("task 7: a value naming one the item has is picked, and shows as on Wikidata", () => {
  // Radnóti Miklós (Q142434704): "Imre Varga" is its creator Varga Imre (Q558415), not another Imre Varga.
  const f = {
    kind: "item",
    key: null,
    existing: ["Q558415"],
    single: false,
    candidates: [
      { qid: "Q558415", linked: false },
      { qid: "Q57305678", linked: false },
    ],
  };
  assert.equal(defaultPick(f), "Q558415");
  assert.equal(factPresent(f, defaultPick(f)), true);
  assert.equal(defaultPick({ ...f, existing: [] }), null);
});
