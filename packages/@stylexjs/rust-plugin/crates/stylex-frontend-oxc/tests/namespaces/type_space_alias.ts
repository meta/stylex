namespace N { export interface I { a: number } export const I = 1; }
namespace M { import J = N.I; let t: J; const v = J; }
import K = N.I;
let kt: K;
const kv = K;
