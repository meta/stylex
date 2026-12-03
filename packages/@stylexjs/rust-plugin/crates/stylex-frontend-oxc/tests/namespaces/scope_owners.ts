namespace N { export const a = 1; export type T = number; }
namespace N {
  function f(p: T) { return a + p; }
  function g() { { let q = 1; return a + q; } }
  const h = (x: number) => { const y = a; return x + y; };
  class C { m(z: T) { return a + z; } static { const s = a; } }
  const o = { k: a, get g() { return a; }, set s(v: number) { a; }, m() { return a; } };
  try { a; } catch (e) { const c = a + e; }
  for (let i = 0; i < a; i++) { const j = a; }
  switch (a) { case 1: { const w = a; } }
  label: for (const t of [a]) { break label; }
}
namespace N.Inner { function d(r: T) { return a + r; } }
