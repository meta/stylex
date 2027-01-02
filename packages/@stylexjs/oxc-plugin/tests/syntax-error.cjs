// Parse errors keep the parser's wording. Two match when they point at the same place, so
// `where` keeps the file prefix, position and code frame, and drops the words.
const FIRST = /^((?:unknown|\/[^\n:]*|[A-Za-z]:\\[^\n:]*): )?[^\n]* (\(\d+:\d+\))(?=\n|$)/;
const where = (message) => (typeof message === 'string' ? message.replace(FIRST, '$1$2') : message);

function whereDeep(v) {
  if (typeof v === 'string') return where(v);
  if (Array.isArray(v)) return v.map(whereDeep);
  if (v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) {
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, whereDeep(x)]));
  }
  return v;
}

module.exports = { where, whereDeep };
