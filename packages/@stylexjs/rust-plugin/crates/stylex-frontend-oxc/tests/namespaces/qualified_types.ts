namespace N { export namespace M { export interface I { n: number } export class C {} } }
import I = N.M.I;
let i: I;
namespace Z { import J = N.M; let j: J.I; let c: J.C; const cc = new J.C(); }
namespace Z { let k: N.M.I; }
