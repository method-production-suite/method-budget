// View tabs: a category or an account of an open budget in a tab of its own
// (Open in New Tab; decisions.md, entry 106). A view tab is another place to
// look at the same open budget from, not a copy: the budget has one file, one
// undo history and one saved state, all in its own tab, which Rust keeps
// (src/tabs.rs). Rust knows nothing of view tabs. Each pane keeps its own
// (pane.js: `views`, and `viewId`, the one in front), for as long as the
// window is open; they are never saved.
//
// A view: { id, doc, at, label }. `id` is negative, so it is never a budget's
// id, and works wherever the tab strip takes one; `doc` is its budget; `at`
// is where it was left (main.js, whereHere), while it isn't in front.
//
// In a strip a budget's views come right after its own tab, and stay there
// when tabs move. This file holds the rules, which need no page; main.js
// does the rest.

/** True when tab `id` is a view tab. */
export function isView(id) {
  return typeof id === 'number' && id < 0;
}

/** A strip's tab ids in order: each budget of `docs`, then its views. */
export function stripIds(docs, views) {
  return docs.flatMap((doc) => [doc, ...views.filter((v) => v.doc === doc).map((v) => v.id)]);
}

/** `views` without those whose budget isn't among `docs`. */
export function keptViews(docs, views) {
  return views.every((v) => docs.includes(v.doc)) ? views : views.filter((v) => docs.includes(v.doc));
}

/** Whether two places ({ level, cat, acct }) are the same category or account. */
export function samePlace(a, b) {
  if (a.level !== b.level) return false;
  const cat = (x, y) => Boolean(x && y) && x.code === y.code && x.ti === y.ti;
  const acct = (x, y) => Boolean(x && y) && x.code === y.code && x.ai === y.ai;
  if (a.level === 'topsheet') return true;
  if (!cat(a.cat, b.cat)) return false;
  return a.level === 'accounts' || acct(a.acct, b.acct);
}

/**
 * Where budget `id` goes among `docs` when its tab moves to place `to` of the
 * strip (as the strip counts: its place once it has been taken out), or by
 * `step` (-1 or 1) budgets. Null: it stays.
 */
export function movedDoc(docs, views, id, to, step = 0) {
  const from = docs.indexOf(id);
  if (from < 0) return null;
  let at;
  if (step) {
    at = from + step;
  } else {
    // Never in among another budget's views: beside the budget it lands on.
    const ids = stripIds(docs, views);
    if (to === ids.indexOf(id)) return null;
    const rest = ids.filter((x) => x !== id);
    const right = to > ids.indexOf(id);
    const near = rest[right ? to - 1 : to];
    const v = views.find((x) => x.id === near);
    at = docs.indexOf(v ? v.doc : near);
  }
  return at < 0 || at >= docs.length || at === from ? null : at;
}

/** `views` with view `id` moved the same way, among its own budget's views. */
export function movedView(docs, views, id, to, step = 0) {
  const v = views.find((x) => x.id === id);
  if (!v) return views;
  const mates = views.filter((x) => x.doc === v.doc);
  const from = mates.indexOf(v);
  let at;
  if (step) {
    at = from + step;
  } else {
    const before = stripIds(docs, views).filter((x) => x !== id).slice(0, to);
    at = mates.filter((x) => x !== v && before.includes(x.id)).length;
  }
  if (at < 0 || at >= mates.length || at === from) return views;
  mates.splice(from, 1);
  mates.splice(at, 0, v);
  return views.map((x) => (x.doc === v.doc ? mates.shift() : x));
}
