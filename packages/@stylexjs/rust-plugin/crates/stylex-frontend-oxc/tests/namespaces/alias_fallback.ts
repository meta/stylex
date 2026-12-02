const x = 1;
namespace N { export type T = number; export namespace E {} }
namespace M {
  import x = N.T;
  const y = x;
  let z: x;
}
function outer() {
  const p = 2;
  namespace_like();
}
namespace Q { import p = N.E; const r = p; }
import x2 = N.T;
const use2 = x2;
