// File > Import Spreadsheet… on an edited export of the budget in front
// (src/sheet_import.rs; method-session's sheet_update): every cell that
// differs, with what the budget holds and what the sheet says, each with a
// box to tick. Rust says which start ticked. Update changes the ticked ones
// as one undo step; nothing changes before that, and an unticked cell stays.
//
// Everything is drawn with el() and textContent: text from a spreadsheet is
// never read as HTML.

import { el } from './dom.js';
import { customDialog } from './modal.js';
import { money } from './format.js';
import { t } from './i18n.js';

const FIELDS = {
  description: t('sheetimport.field.description'),
  amount: t('sheetimport.field.amount'),
  unit: t('sheetimport.field.unit'),
  x: t('sheetimport.field.x'),
  unit2: t('sheetupdate.field.unit2'),
  rate: t('sheetimport.field.rate'),
  unit3: t('sheetupdate.field.unit3'),
  x4: t('sheetimport.field.x4'),
  unit4: t('sheetupdate.field.unit4'),
  currency: t('sheetimport.field.currency'),
  fringes: t('sheetimport.field.fringes'),
  groups: t('sheetimport.field.groups'),
  set: t('sheetimport.field.set'),
  location: t('sheetimport.field.location'),
  global: t('sheetupdate.field.global'),
};

const WHY = {
  changed_here: t('sheetupdate.why.changed_here'),
  unchecked: t('sheetupdate.why.unchecked'),
  replaces_formula: t('sheetupdate.why.replaces_formula'),
  emptied: t('sheetupdate.why.emptied'),
  other_line: t('sheetupdate.why.other_line'),
};

const SKIP = {
  new: t('sheetupdate.skip.new'),
  unknown: t('sheetupdate.skip.unknown'),
  twice: t('sheetupdate.skip.twice'),
  no_global: t('sheetupdate.skip.no_global'),
  account: t('sheetupdate.skip.account'),
  kind: t('sheetupdate.skip.kind'),
  note: t('sheetupdate.skip.note'),
  fringe_range: t('sheetupdate.skip.fringe_range'),
  total: t('sheetupdate.skip.total'),
  included: t('sheetupdate.skip.included'),
  formula_cleared: t('sheetupdate.skip.formula_cleared'),
};

/** What Rust gets for the ticked changes (`ticked`: a Set of their ids). */
export function picksFrom(changes, ticked) {
  return changes.filter((c) => !c.problem && ticked.has(c.id)).map(({ id, before, after }) => ({ id, before, after }));
}

/**
 * The review of `review` (sheet_update_review's). `addNew()` shows the
 * ordinary import of the same file. `ctx`: { invoke, apply(view), toast,
 * focus() }.
 */
export function showUpdate(ctx, picked, review, addNew) {
  const changes = review.changes;
  const ticked = new Set(changes.filter((c) => c.ticked && !c.problem).map((c) => c.id));
  const boxes = new Map();
  let seq = 0;
  // Off until Rust has said what the ticked changes come to.
  let ready = false;

  customDialog(
    (close) => {
      const total = el('p', { class: 'si-summary-main', attrs: { 'aria-live': 'polite' } });
      const error = el('p', { class: 'modal-error', attrs: { role: 'alert' } });
      const ok = el('button', { class: 'btn btn-primary', attrs: { type: 'button' } });
      const cancel = el('button', { class: 'btn', text: t('modal.cancel'), attrs: { type: 'button', 'data-autofocus': true } });
      const other = el('button', { class: 'btn btn-quiet', text: t('sheetupdate.add_new'), attrs: { type: 'button' } });

      const draw = () => {
        const n = picksFrom(changes, ticked).length;
        ok.disabled = !ready || n === 0;
        ok.textContent = n ? t('sheetupdate.apply_n', { count: n }) : t('sheetupdate.apply');
        for (const [id, box] of boxes) box.checked = ticked.has(id);
      };
      const fail = (e) => {
        error.textContent = e ? String(e) : '';
        error.hidden = !e;
      };
      const refresh = async () => {
        const mine = ++seq;
        ready = false;
        draw();
        try {
          const r = await ctx.invoke('sheet_update_totals', { token: picked.token, picks: picksFrom(changes, ticked) });
          if (mine !== seq) return;
          total.textContent = t('sheetupdate.total', { before: money(r.before), after: money(r.after) });
          ready = true;
          fail('');
        } catch (e) {
          if (mine !== seq) return;
          total.textContent = '';
          fail(e);
        }
        draw();
      };
      const tickAll = (on) => {
        ticked.clear();
        if (on) for (const c of changes) if (!c.problem) ticked.add(c.id);
        refresh();
      };

      const row = (c) => {
        const field = FIELDS[c.field] || c.field;
        const box = el('input', { attrs: { type: 'checkbox', 'aria-label': t('sheetupdate.tick', { field, what: c.what, before: c.before, after: c.after }) } });
        if (c.problem) box.disabled = true;
        else boxes.set(c.id, box);
        box.addEventListener('change', () => {
          if (box.checked) ticked.add(c.id);
          else ticked.delete(c.id);
          refresh();
        });
        // The sentence above the table says it for every row.
        const why = c.problem ? [c.problem] : c.why.filter((w) => review.checked || w !== 'unchecked').map((w) => WHY[w] || w);
        const effect = c.effect === null || c.effect === undefined ? '' : c.effect > 0 ? `+${money(c.effect)}` : money(c.effect);
        return el(
          'tr',
          {},
          el('td', {}, box),
          el('td', { class: 'num', text: String(c.sheet_row) }),
          el('td', { text: c.account }),
          el('td', { class: 'si-desc', text: c.what, title: c.what }),
          el('td', { text: field }),
          el('td', { class: 'su-value', text: c.before }),
          el('td', { class: 'su-value', text: c.after }),
          el('td', { class: 'num', text: effect }),
          el('td', { class: 'su-why', text: why.join(' ') }),
        );
      };
      const heads = [
        ['', t('sheetupdate.col.tick')],
        ['num', t('sheetupdate.col.row')],
        ['', t('sheetupdate.col.account')],
        ['si-desc', t('sheetupdate.col.what')],
        ['', t('sheetupdate.col.field')],
        ['', t('sheetupdate.col.now')],
        ['', t('sheetupdate.col.sheet')],
        ['num', t('sheetupdate.col.effect')],
        ['', t('sheetupdate.col.why')],
      ];

      const parts = [];
      if (review.foreign) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.foreign') }));
      if (review.sorted) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.sorted') }));
      else if (review.many) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.many', { count: review.many }) }));
      if (!review.foreign && !review.checked && changes.length) parts.push(el('p', { class: 'si-note', text: t('sheetupdate.unchecked') }));
      // What wasn't read comes before what differs: it may be why little does.
      const columns = (list) => ({ columns: list.join(', ') });
      if (review.missing_columns.length) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.missing_columns', columns(review.missing_columns)) }));
      if (review.repeated_columns.length) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.repeated_columns', columns(review.repeated_columns)) }));
      if (review.extra_columns.length) parts.push(el('p', { class: 'si-note', text: t('sheetupdate.extra_columns', columns(review.extra_columns)) }));
      if (review.other_sheets.length) parts.push(el('p', { class: 'si-bad', text: t('sheetupdate.other_sheets', { sheets: review.other_sheets.join(', ') }) }));
      if (picked.sheets.length > 1) {
        const sheet = review.sheet;
        const globals = review.globals_sheet;
        parts.push(el('p', { class: 'si-note', text: globals ? t('sheetupdate.read', { sheet, globals }) : t('sheetupdate.no_globals', { sheet }) }));
      }
      if (changes.length) {
        const all = el('button', { class: 'btn', text: t('sheetupdate.all'), attrs: { type: 'button' } });
        const none = el('button', { class: 'btn', text: t('sheetupdate.none'), attrs: { type: 'button' } });
        all.addEventListener('click', () => tickAll(true));
        none.addEventListener('click', () => tickAll(false));
        const table = el(
          'table',
          { class: 'si-table' },
          el('thead', {}, el('tr', {}, ...heads.map(([cls, text]) => el('th', { class: cls, text, attrs: { scope: 'col' } })))),
          el('tbody', {}, ...changes.map(row)),
        );
        parts.push(el('div', { class: 'si-presets' }, all, none), el('div', { class: 'si-table-wrap su-table' }, table));
      } else {
        parts.push(el('p', { class: 'modal-message', text: t('sheetupdate.same') }));
      }
      if (review.missing && !review.foreign) parts.push(el('p', { class: 'si-note', text: t('sheetupdate.missing', { count: review.missing }) }));
      if (review.skipped_count) {
        const items = review.skipped.map((s) => el('li', { text: t('sheetupdate.skipped_row', { sheet: s.sheet, row: s.row, what: s.what, why: SKIP[s.skip] || s.skip }) }));
        const more = review.skipped_count - review.skipped.length;
        if (more > 0) items.push(el('li', { class: 'si-more', text: t('sheetupdate.skipped_more', { count: more }) }));
        parts.push(el('details', { class: 'si-details', attrs: { open: true } }, el('summary', { text: t('sheetupdate.skipped', { count: review.skipped_count }) }), el('ul', { class: 'si-notes' }, ...items)));
      }

      cancel.addEventListener('click', () => close());
      other.addEventListener('click', () => {
        close();
        addNew();
      });
      ok.addEventListener('click', async () => {
        if (ok.disabled) return;
        seq++;
        ready = false;
        ok.disabled = true;
        try {
          const r = await ctx.invoke('sheet_update', { token: picked.token, picks: picksFrom(changes, ticked) });
          close();
          if (r && r.view) ctx.apply(r.view);
          if (r && r.message) ctx.toast(r.message);
        } catch (e) {
          fail(e);
        }
      });

      fail('');
      refresh();
      return el(
        'div',
        { class: 'modal si-dialog su-dialog', attrs: { role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'su-title' } },
        el('h2', { class: 'modal-title', text: t('sheetupdate.title', { file: picked.file }), attrs: { id: 'su-title' } }),
        el('p', { class: 'modal-message', text: t('sheetupdate.intro') }),
        el('div', { class: 'si-scroll' }, ...parts),
        total,
        error,
        el('div', { class: 'modal-actions' }, other, cancel, ok),
      );
    },
    {
      onClose: () => {
        seq++;
        ctx.focus();
      },
    },
  );
}
