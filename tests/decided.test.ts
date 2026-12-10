import { test } from "node:test";
import assert from "node:assert/strict";
import { shownDecision } from "../src/decided.ts";

const saved = { kind: "exported" };
const linked = { kind: "accepted" };
const notThis = { kind: "rejected" };

test("an item saved earlier and now linked on OSM shows no Saved banner", () => {
  assert.equal(shownDecision(saved, "linked"), undefined);
});

test("a saved item not yet seen on OSM still shows it was saved", () => {
  assert.equal(shownDecision(saved, "suggested"), saved);
  assert.equal(shownDecision(saved, "ambiguous"), saved);
});

test("decisions made now are shown whatever the status", () => {
  assert.equal(shownDecision(linked, "linked"), linked);
  assert.equal(shownDecision(notThis, "linked"), notThis);
  assert.equal(shownDecision(linked, "suggested"), linked);
});

test("an untouched item shows no decision", () => {
  assert.equal(shownDecision(undefined, "linked"), undefined);
  assert.equal(shownDecision(undefined, "suggested"), undefined);
});

import { linksToAdd } from "../src/decided.ts";

test("Add N links counts the ticked tags the object lacks", () => {
  const choices = { wikidata: { on: true }, wikipedia: { on: false }, wikimedia_commons: { on: false } };
  // The Sacred Heart church: only wikipedia is missing, unticked at first (an Esperanto article).
  assert.equal(linksToAdd(choices, ["wikipedia"]), 0);
  choices.wikipedia.on = true;
  assert.equal(linksToAdd(choices, ["wikipedia"]), 1);
  // A tag the object has already is not counted, ticked or not.
  choices.wikimedia_commons.on = true;
  assert.equal(linksToAdd(choices, ["wikipedia"]), 1);
});

import { stillMissing } from "../src/decided.ts";

test("tags saved in this session are no longer missing", () => {
  const saved = { kind: "exported", tags: { "artist:wikidata": "Q15102392" } };
  assert.deepEqual(stillMissing(["artist:wikidata"], saved), []);
  assert.deepEqual(stillMissing(["artist:wikidata", "wikipedia"], saved), ["wikipedia"]);
  // Accepted but not saved yet: still to be added.
  assert.deepEqual(stillMissing(["artist:wikidata"], { kind: "accepted", tags: { "artist:wikidata": "Q1" } }), ["artist:wikidata"]);
  assert.deepEqual(stillMissing(["wikipedia"], undefined), ["wikipedia"]);
});
