// Parse errors carry the parser's wording, not StyleX's. Babel's end their first line with
// `(line:column)`, after an optional file prefix. Two parse errors match when they point at the
// same place, so `where` keeps the prefix, the position and the code frame, and drops the words.
// StyleX's own errors have no position there and stay as they are.
const FIRST = /^((?:unknown|\/[^\n:]*|[A-Za-z]:\\[^\n:]*): )?[^\n]* (\(\d+:\d+\))(?=\n|$)/;
const where = (message) => (typeof message === 'string' ? message.replace(FIRST, '$1$2') : message);

// `where` on every string in a JSON-like value.
function whereDeep(v) {
  if (typeof v === 'string') return where(v);
  if (Array.isArray(v)) return v.map(whereDeep);
  if (v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) {
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, whereDeep(x)]));
  }
  return v;
}

module.exports = { where, whereDeep };
