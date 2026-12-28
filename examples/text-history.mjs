import { createHash } from 'node:crypto';

/** Returns the name of a text: the first 16 hex digits of its SHA-1. */
export const sum = (text) => createHash('sha1').update(text).digest('hex').slice(0, 16);

/** Returns `text` after a cut `[line, lines out, text in]`, or null when the cut falls outside it. */
export function apply(text, [at, out, add]) {
  const lines = text.split('\n');
  if (at + out > lines.length) return null;
  lines.splice(at, out, ...(add === null ? [] : [add]));
  return lines.join('\n');
}

/**
 * Returns the texts of the `text` events of one card, in history order: `{md, was}` for each, the text after and before
 * the edit, or null when the version it stands on is not in `events`. Reads the lines written whole (`{md, was}`), the
 * first of a card (`{md, undo}`) and the differences (`{base, gap?, cut, sum}`). Changes nothing in `events`.
 */
export function texts(events) {
  const known = new Map();
  return events.filter((e) => e.kind === 'text').map((e) => {
    let was = e.was ?? null, md = e.md ?? null;
    if (e.undo) was = apply(md, e.undo);
    else if (e.base) {
      const base = known.get(e.base) ?? null;
      was = base !== null && e.gap ? apply(base, e.gap) : base;
      md = was === null ? null : apply(was, e.cut);
      if (md === null || sum(md) !== e.sum) return null;
    }
    if (md === null) return null;
    known.set(sum(md), md);
    return { md, was };
  });
}
