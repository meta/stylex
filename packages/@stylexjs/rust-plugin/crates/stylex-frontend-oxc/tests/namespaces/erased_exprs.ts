namespace N { export const k = 'a'; export const p = 1; export const q = 2; }
namespace N {
  interface I { [(() => { var p = 1; return p; })()]: number; }
  type L = { [(class C { static q = q; m(p = k) { return p + C.q; } }).name]: string };
  type M = { [((p = k, { q } = { q: p }) => q)()]: string };
  type O = { [(function k() { return k; })()]: string };
}
