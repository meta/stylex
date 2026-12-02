namespace N {
  export const a = 1;
  export function f() { return a + b; }
  let hidden = 2;
}
namespace N {
  export const b = a + f();
  const local = b + hidden;
  export class K { m() { return a + local; } }
}
const out = N.a + N.b;
use(a, b, f, hidden);
