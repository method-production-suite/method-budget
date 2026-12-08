// The questions Rust asks in this window before a save replaces a file
// (src/ask.rs). Cancel has the focus, so Enter is as safe as Escape.
//
// Rust sends `question` ({ id, title, message, action }) to the window the
// save came from, and waits. The page says it is here, shows the question
// over whatever is open (a save can start from a dialog) and answers once.

import { answerNow } from './api.js';
import { questionDialog } from './modal.js';

// The questions on screen, by id.
const asking = new Map();

/** Starts listening, as the window labelled `label`. */
export function listenForQuestions(label) {
  const events = window.__TAURI__ && window.__TAURI__.event;
  if (!events || typeof events.listen !== 'function') return;
  events.listen('question', (e) => ask(e.payload), { target: label }).catch(() => {});
  // Rust gave up on one: this window was hidden.
  events.listen('question-over', (e) => asking.get(e.payload)?.abort(), { target: label }).catch(() => {});
}

async function ask(q) {
  if (!q || typeof q !== 'object') return;
  // Rust stops waiting for a page that doesn't say it is here, and asks in a
  // system dialog instead: then there is nothing left to ask.
  const over = new AbortController();
  asking.set(q.id, over);
  if (!(await answerNow(q.id, null)) || over.signal.aborted) {
    asking.delete(q.id);
    return;
  }
  const yes = await questionDialog({ title: q.title, message: q.message, confirmText: q.action, signal: over.signal });
  asking.delete(q.id);
  await answerNow(q.id, yes === true);
}
