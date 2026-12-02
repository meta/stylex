namespace N { export namespace M { export const v = 1; export type T = string; } }
import x = N.M;
import y = N.M.v;
const z = x.v + y;
let t: x.T;
namespace O {
  import w = N.M;
  export const u = w.v;
  let s: w.T;
}
namespace O { const r = u; }
