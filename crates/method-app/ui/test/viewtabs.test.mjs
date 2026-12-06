// Categories and accounts in tabs of their own (viewtabs.js): where they sit
// in a strip, and how tabs move.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isView, keptViews, movedDoc, movedView, samePlace, stripIds } from '../js/viewtabs.js';

const view = (id, doc) => ({ id, doc });
const A = view(-1, 1);
const B = view(-2, 1);
const C = view(-3, 3);
const views = [A, C, B];
const docs = [1, 2, 3];

test('a budget is followed by its views', () => {
  assert.deepEqual(stripIds(docs, views), [1, -1, -2, 2, 3, -3]);
  assert.deepEqual(stripIds(docs, []), docs);
  assert.ok(isView(-1));
  assert.ok(!isView(0) && !isView(1) && !isView(null) && !isView('-1'));
});

test('views go with their budget', () => {
  assert.equal(keptViews(docs, views), views);
  assert.deepEqual(keptViews([2, 3], views), [C]);
  assert.deepEqual(keptViews([], views), []);
});

test('the same place is the same category or account', () => {
  const cat = (code, ti) => ({ level: 'accounts', cat: { code, ti }, acct: null });
  const acct = (code, ai) => ({ level: 'details', cat: { code: '10', ti: 0 }, acct: { code, ai } });
  assert.ok(samePlace(cat('10', 0), cat('10', 0)));
  assert.ok(!samePlace(cat('10', 0), cat('10', 4)));
  assert.ok(samePlace(acct('10-01', 0), acct('10-01', 0)));
  assert.ok(!samePlace(acct('10-01', 0), acct('10-02', 1)));
  assert.ok(!samePlace(cat('10', 0), acct('10-01', 0)));
  assert.ok(samePlace({ level: 'topsheet', cat: { code: '10', ti: 0 } }, { level: 'topsheet', cat: null }));
});

test('a budget moves past another and its views, never in among them', () => {
  // The strip is 1 -1 -2 2 3 -3; `to` is the place once the tab is taken out.
  assert.equal(movedDoc(docs, views, 1, 3), 1); // dropped after 2
  assert.equal(movedDoc(docs, views, 1, 4), 2); // after 3
  assert.equal(movedDoc(docs, views, 1, 5), 2); // after 3's view
  assert.equal(movedDoc(docs, views, 1, 1), null); // among its own views
  assert.equal(movedDoc(docs, views, 2, 2), 0); // before 1's second view
  assert.equal(movedDoc(docs, views, 2, 0), 0);
  assert.equal(movedDoc(docs, views, 3, 3), 1); // before 2
  assert.equal(movedDoc(docs, views, 9, 0), null);
});

test('the keys move a budget one budget at a time', () => {
  assert.equal(movedDoc(docs, views, 1, 1, 1), 1);
  assert.equal(movedDoc(docs, views, 2, 2, -1), 0);
  assert.equal(movedDoc(docs, views, 3, 5, 1), null);
  assert.equal(movedDoc(docs, views, 1, -1, -1), null);
});

test('with no views, a budget goes where it is dropped', () => {
  for (const id of docs) {
    for (let to = 0; to < docs.length; to += 1) {
      assert.equal(movedDoc(docs, [], id, to), to === docs.indexOf(id) ? null : to);
    }
  }
});

test('a view moves among its own budget’s views', () => {
  const after = (id, to, step) => stripIds(docs, movedView(docs, views, id, to, step));
  assert.deepEqual(after(-1, 2), [1, -2, -1, 2, 3, -3]);
  assert.deepEqual(after(-2, 1), [1, -2, -1, 2, 3, -3]);
  assert.deepEqual(after(-1, 5), [1, -2, -1, 2, 3, -3]); // dropped far away: the end of its own
  assert.deepEqual(after(-2, 0), [1, -2, -1, 2, 3, -3]);
  assert.deepEqual(after(-1, 2, 1), [1, -2, -1, 2, 3, -3]);
  for (const stays of [movedView(docs, views, -1, 0, -1), movedView(docs, views, -3, 0), movedView(docs, views, -9, 0)]) assert.equal(stays, views);
  // The list it was given isn't changed.
  assert.deepEqual(views, [A, C, B]);
});
