// The part of the browser smoke test (web-smoke.mjs) that opens categories
// and accounts in tabs of their own (ui/js/viewtabs.js; decisions.md, entry
// 106): the context menu, a middle click and the keyboard open them; each
// keeps its own place; an edit in one shows in the others, with one undo
// history and one unsaved dot; closing one closes only the tab, and closing
// the budget closes them all; and they live with split view.

/** @param ctx { evaluate, until, fail, send, url } from web-smoke.mjs */
export async function viewTabs({ evaluate, until, fail, send, url }) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const eq = (what, got, want) => {
    if (JSON.stringify(got) !== JSON.stringify(want)) fail(`${what}: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`);
  };
  const is = (what, expression, want) =>
    until(`${what} to be ${JSON.stringify(want)}`, `JSON.stringify(${expression}) === ${JSON.stringify(JSON.stringify(want))}`, 8_000).catch(async (e) => {
      console.error(`web-smoke: ${what} is ${JSON.stringify(await evaluate(expression))}`);
      throw e;
    });

  // A pane's strip: 0 the page's own, 1 the one split view makes.
  const STRIP = (p = 0) => (p === 0 ? `document.getElementById('tabbar')` : `document.querySelector('.pane-1 .tabbar')`);
  const HOST = (p = 0) => (p === 0 ? `document.getElementById('grid-host')` : `document.querySelector('.pane-1 .grid-host')`);
  const TABS = (p = 0) => `[...${STRIP(p)}.querySelectorAll('.doc-tab')].map((e) => (e.classList.contains('is-active') ? '>' : '') + e.querySelector('.doc-tab-label').textContent + (e.querySelector('.doc-tab-dot') ? '*' : ''))`;
  const CRUMB = (p = 0) => `${p === 0 ? `document.getElementById('crumbs')` : `document.querySelector('.pane-1 .crumbs')`}.querySelector('.crumb.current')?.textContent`;
  const GRAND = `[...document.querySelectorAll('#footer .stat')].find((e) => e.querySelector('.stat-label')?.textContent === 'Grand total')?.querySelector('.stat-value').textContent`;
  const DIRTY = `!document.getElementById('doc-dirty').hidden`;
  // Real input, so the page sees what it would from a person.
  const at = async (expression) => {
    const r = await evaluate(`(() => { const e = ${expression}; if (!e) return null; e.scrollIntoView({ block: 'nearest', inline: 'nearest' }); const r = e.getBoundingClientRect(); return { x: r.left + Math.min(30, r.width / 2), y: r.top + r.height / 2 }; })()`);
    if (!r) fail(`nothing to click: ${expression}`);
    return r;
  };
  const click = async (expression, { button = 'left', clickCount = 1, modifiers = 0 } = {}) => {
    const { x, y } = await at(expression);
    for (let n = 1; n <= clickCount; n += 1) {
      await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button, clickCount: n, modifiers });
      await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button, clickCount: n, modifiers });
    }
  };
  // Cmd on a Mac, Ctrl elsewhere (DevTools: 4 and 2; 8 is Shift).
  const MOD = (await evaluate(`/Mac/.test(navigator.platform)`)) ? 4 : 2;
  const press = async (key, modifiers = 0) => {
    const code = { ArrowDown: 40, ArrowUp: 38, Enter: 13, Tab: 9, Escape: 27 }[key] || key.toUpperCase().charCodeAt(0);
    await send('Input.dispatchKeyEvent', { type: 'rawKeyDown', key, code: key.length === 1 ? `Key${key.toUpperCase()}` : key, windowsVirtualKeyCode: code, modifiers });
    await send('Input.dispatchKeyEvent', { type: 'keyUp', key, code: key.length === 1 ? `Key${key.toUpperCase()}` : key, windowsVirtualKeyCode: code, modifiers });
  };
  const ROW = (text, p = 0) => `[...${HOST(p)}.querySelectorAll('tbody tr')].find((e) => e.textContent.includes(${JSON.stringify(text)}))?.cells[0]`;
  const TAB = (label, p = 0) => `[...${STRIP(p)}.querySelectorAll('.doc-tab')].find((e) => e.querySelector('.doc-tab-label').textContent === ${JSON.stringify(label)})`;
  const tab = (label, p = 0) => click(`${TAB(label, p)}?.querySelector('.doc-tab-btn')`);
  const menu = async (label) => {
    const item = `[...document.querySelectorAll('[role=menuitem]')].find((e) => e.textContent.startsWith(${JSON.stringify(label)}))`;
    await until(`the menu's ${label}`, `Boolean(${item})`, 5_000);
    await click(item);
  };
  const CELL = (row, p = 0) => `${HOST(p)}.querySelectorAll('tbody tr')[${row}].textContent`;

  await send('Page.navigate', { url });
  await until('the sample budget', `document.title.startsWith('smoke-sample.mthd')`);
  await until('the topsheet', `Boolean(${ROW('Camera')})`);
  await is('the tabs', TABS(), ['>smoke-sample']);
  const own = 'smoke-sample';
  const grand = await evaluate(GRAND);
  const cats = await evaluate(`[...${HOST()}.querySelectorAll('tbody tr')].map((e) => [e.cells[0].textContent, e.cells[1].textContent])`);
  const of = (name) => `${cats.find((c) => c[1].startsWith(name))[0]} ${cats.find((c) => c[1].startsWith(name))[1]}`.trim();
  const [first, second] = [cats[0][1], cats[1][1]].map((n) => of(n));

  // The context menu opens a category in front.
  await click(ROW(cats[0][1]), { button: 'right' });
  await menu('Open in new tab');
  await is('a category in its own tab', TABS(), [own, `>${first}`]);
  await is('its place', CRUMB(), first);
  eq('opening a view changed the total', await evaluate(GRAND), grand);
  if (await evaluate(DIRTY)) fail('opening a view made the budget unsaved');
  eq('its name for a screen reader', await evaluate(`${TAB(first)}.querySelector('.doc-tab-btn').getAttribute('aria-label')`), `${first}, in ${own}`);

  // An account from there, with the keyboard; then one behind, by a middle click.
  const accounts = await evaluate(`[...${HOST()}.querySelectorAll('tbody tr')].map((e) => [e.cells[0].textContent, e.cells[1].textContent])`);
  const acct = `${accounts[0][0]} ${accounts[0][1]}`;
  const acct2 = `${accounts[1][0]} ${accounts[1][1]}`;
  await press('ArrowDown', MOD | 8);
  await is('an account in its own tab', TABS(), [own, first, `>${acct}`]);
  await is('the account', CRUMB(), acct);
  await tab(first);
  await is('back in the category', CRUMB(), first);
  await click(ROW(accounts[1][1]), { button: 'middle' });
  await is('an account behind', TABS(), [own, `>${first}`, acct, acct2]);
  // The same place again comes to the front: no second tab.
  await click(ROW(accounts[1][1]), { button: 'middle' });
  await is('no second tab for it', TABS(), [own, `>${first}`, acct, acct2]);
  // Cmd (Ctrl) and a double-click, on the topsheet, which is where the budget's own tab was left.
  await tab(own);
  await is('the budget’s own tab', CRUMB(), await evaluate(`document.getElementById('crumbs').firstElementChild.textContent`));
  await click(ROW(cats[1][1]), { clickCount: 2, modifiers: MOD });
  await is('another category', TABS(), [own, first, acct, acct2, `>${second}`]);
  await is('its place', CRUMB(), second);

  // Each keeps its own place, however they are gone through.
  for (const [label, crumb] of [[acct2, acct2], [first, first], [acct, acct], [second, second]]) {
    await tab(label);
    await is(`${label} in front`, CRUMB(), crumb);
  }
  // Clicked through faster than an account can be fetched, the last one wins.
  await evaluate(`(() => { for (const l of ${JSON.stringify([acct, acct2, own, acct, first, acct2])}) [...${STRIP()}.querySelectorAll('.doc-tab')].find((e) => e.querySelector('.doc-tab-label').textContent === l).querySelector('.doc-tab-btn').click(); })()`);
  await is('the last one clicked', TABS(), [own, first, acct, `>${acct2}`, second]);
  await is('the last one clicked is shown', CRUMB(), acct2);
  await tab(acct);
  await is('and the others kept their places', CRUMB(), acct);
  await tab(first);
  await is('and the others kept their places', CRUMB(), first);

  // An edit in one shows in the others: one budget, one undo history, one dot.
  await tab(acct);
  await is('the account', CRUMB(), acct);
  const lineBefore = await evaluate(CELL(0));
  await evaluate(`${HOST()}.focus()`);
  // Type into the first line's rate.
  const rateCell = `[...${HOST()}.querySelectorAll('thead th')].findIndex((e) => e.textContent.trim() === 'Rate')`;
  await click(`${HOST()}.querySelectorAll('tbody tr')[0].cells[${rateCell}]`, { clickCount: 2 });
  await until('the cell editor', `Boolean(${HOST()}.querySelector('td input'))`, 5_000);
  await evaluate(`(() => { const i = ${HOST()}.querySelector('td input'); i.value = '12345'; i.dispatchEvent(new Event('input', { bubbles: true })); })()`);
  await press('Tab'); // (Enter on the last line would add another)
  await until('the edit', `${GRAND} !== ${JSON.stringify(grand)}`, 8_000);
  const edited = await evaluate(GRAND);
  await is('one dot, on the budget', TABS(), [`${own}*`, first, `>${acct}`, acct2, second]);
  await tab(first);
  await is('the category', CRUMB(), first);
  if (!(await evaluate(`${ROW(accounts[0][1])}.parentElement.textContent`)).includes('12,345')) fail('the category’s tab does not show the account’s edit');
  eq('the total in another tab', await evaluate(GRAND), edited);
  // Undo from a tab other than the one it was made in.
  await click(`document.getElementById('btn-undo')`);
  await is('the edit undone', GRAND, grand);
  await tab(acct);
  await is('the account', CRUMB(), acct);
  eq('the undone line', await evaluate(CELL(0)), lineBefore);

  // A middle click pastes nothing (Linux pastes the text last selected). Only
  // Linux does it by itself, so elsewhere the paste is made here; the same one
  // without the click does go in, or this would prove nothing.
  const PASTE = `(() => { const d = new DataTransfer(); d.setData('text/plain', '777'); document.dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true, cancelable: true })); })()`;
  const RATE = `${HOST()}.querySelectorAll('tbody tr')[0].cells[${rateCell}]`;
  await click(RATE);
  await click(RATE, { button: 'middle' });
  await evaluate(PASTE);
  await pause(700);
  eq('the total after a middle click', await evaluate(GRAND), grand);
  if (await evaluate(DIRTY)) fail('a middle click pasted');
  await evaluate(PASTE);
  await until('a paste without one', `${GRAND} !== ${JSON.stringify(grand)}`, 8_000);
  await click(`document.getElementById('btn-undo')`);
  await is('the paste undone', GRAND, grand);
  eq('the unpasted line', await evaluate(CELL(0)), lineBefore);

  // A view goes where it is taken, and its tab is named after it.
  // (The Undo button may still have the focus, and it has no use for Escape.)
  await evaluate(`${HOST()}.focus()`);
  await press('Escape');
  await is('up a level', CRUMB(), first);
  await is('named after where it is', TABS(), [own, first, `>${first}`, acct2, second]);

  // Closing a view closes only the tab; the one at its left comes forward.
  await click(`${STRIP()}.querySelectorAll('.doc-tab')[2].querySelector('.doc-tab-close')`);
  await is('a view closed', TABS(), [own, `>${first}`, acct2, second]);
  await is('the one at its left', CRUMB(), first);
  await tab(acct2);
  await is('an account', CRUMB(), acct2);
  await click(TAB(acct2), { button: 'middle' });
  await is('closed by a middle click', TABS(), [own, `>${first}`, second]);

  // Another budget: its tab and the first one's views don't mix.
  await click(`${STRIP()}.querySelector('.tabbar-new')`);
  await until('a new budget', `${TABS()}.length === 4`, 8_000);
  const all = await evaluate(TABS());
  eq('the new tab is last and in front', all.slice(0, 3), [own, first, second]);
  const other = all[3].slice(1).replace('*', '');
  await tab(second);
  await is('a view of the first budget', CRUMB(), second);
  eq('its total', await evaluate(GRAND), grand);
  await tab(other);
  await is('the other budget', `${TABS()}.map((x) => x[0] === '>')`, [false, false, false, true]);
  await tab(own);
  await is('the first budget’s own tab', `${TABS()}.map((x) => x[0] === '>')`, [true, false, false, false]);

  // Moving the other budget to the front takes it past the first one and its views.
  await tab(other);
  await is('the other budget', `${TABS()}.map((x) => x[0] === '>')`, [false, false, false, true]);
  await evaluate(`${TAB(other)}.querySelector('.doc-tab-btn').focus()`);
  await evaluate(`document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, shiftKey: true, bubbles: true, cancelable: true }))`);
  await is('moved past a budget and its views', `${TABS()}.map((x) => x.replace(/[>*]/g, ''))`, [other, own, first, second]);

  // Split view: the budget on screen goes in both panes; views stay in theirs.
  await tab(second);
  await is('a view', CRUMB(), second);
  await click(TAB(second), { button: 'right' });
  await menu('Split Right');
  await until('two panes', `Boolean(document.querySelector('.pane-1 .doc-tab'))`, 8_000);
  await is('the right pane, where the view was', CRUMB(1), second);
  await is('the left pane', CRUMB(0), second);
  await is('the right pane has no views yet', TABS(1), [`>${own}`]);
  // One opened in the right pane.
  const inRight = await evaluate(`[...${HOST(1)}.querySelectorAll('tbody tr')].map((e) => [e.cells[0].textContent, e.cells[1].textContent])[0]`);
  const right = `${inRight[0]} ${inRight[1]}`;
  await click(ROW(inRight[1], 1), { button: 'right' });
  await menu('Open in new tab');
  await is('a view in the right pane', TABS(1), [own, `>${right}`]);
  await is('its place', CRUMB(1), right);
  await is('the left pane stays', CRUMB(0), second);
  // Back to one pane: every view comes along, the one in front still in front.
  await click(TAB(right, 1), { button: 'right' });
  await menu('Close Split');
  await is('one pane', `${TABS()}.map((x) => x.replace('*', ''))`, [other, own, first, second, `>${right}`]);
  await is('the view in front', CRUMB(), right);
  await tab(second);
  await is('the left pane’s view', CRUMB(), second);

  // A category renamed elsewhere renames its tab; an account deleted while
  // its tab is behind leaves the tab at the category.
  const engine = (cmd, args) => evaluate(`window.__METHOD_WEB__.invoke('smoke', ${JSON.stringify(cmd)}, ${JSON.stringify(args)}).then(() => true)`);
  await tab(first);
  await is('a category', CRUMB(), first);
  await engine('update_topsheet_row', { index: 0, code: null, name: 'Story, renamed' });
  const renamed = `${cats[0][0]} Story, renamed`;
  await is('its tab renamed', TABS(), [other, `${own}*`, `>${renamed}`, second, right]);
  await click(ROW(accounts[1][1]), { button: 'middle' });
  await is('an account behind', TABS(), [other, `${own}*`, `>${renamed}`, second, right, acct2]);
  await engine('delete_account', { code: accounts[1][0] });
  await until('the account gone', `!${ROW(accounts[1][1])}`, 8_000);
  // (Its tab says where it will open, as soon as the budget changes.)
  await click(`[...${STRIP()}.querySelectorAll('.doc-tab')].at(-1).querySelector('.doc-tab-btn')`);
  await is('the deleted account’s tab, at its category', CRUMB(), renamed);
  if (!(await evaluate(`document.getElementById('toast').hidden`))) fail(`it complained: ${await evaluate(`document.getElementById('toast').textContent`)}`);

  // Closing the budget closes its views, and asks about saving once.
  const open = await evaluate(TABS());
  const ASK = `document.querySelectorAll('[aria-labelledby=unsaved-title]').length`;
  const answer = (text) => click(`[...document.querySelectorAll('[aria-labelledby=unsaved-title] button')].find((b) => b.textContent === ${JSON.stringify(text)})`);
  await click(TAB(own), { button: 'middle' });
  await is('one question', ASK, 1);
  await answer('Cancel');
  await is('no question', ASK, 0);
  eq('Cancel keeps every tab', await evaluate(TABS()), open);
  await click(TAB(own), { button: 'middle' });
  await is('one question', ASK, 1);
  await answer('Close Without Saving');
  await is('the budget and its views closed', TABS(), [`>${other}`]);
  await pause(300);
  eq('questions left', await evaluate(ASK), 0);
  console.log('web-smoke: categories and accounts open in tabs of their own, on the one budget');
}
