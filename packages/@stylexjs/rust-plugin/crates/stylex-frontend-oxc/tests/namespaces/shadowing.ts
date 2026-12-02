const a = 0;
namespace N { export const a = 1; }
namespace N {
  function f(a: number) { return a; }
  const g = () => { const a = 2; return a; };
  let b = a;
  class C { a = a; m(a: string) { return a; } }
  try { } catch (a) { a; }
  for (const a of []) { a; }
  { let a = 3; a; }
}
const c = a;
