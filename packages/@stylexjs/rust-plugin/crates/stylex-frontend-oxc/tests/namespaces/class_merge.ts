class K { static s = 1; m() { return K.t; } }
namespace K { export const t = 1; export type T = number; export interface Opts { a: T } }
namespace K { const u = t; let o: Opts; }
let k: K.T;
const kk = new K();
