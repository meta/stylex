namespace A { export namespace B { export const c = 1; export type D = string; } }
import X = A.B;
import Y = X;
import Z = Y.c;
const v = Z + Y.c + X.c;
let d: Y.D;
namespace W { export import E = A.B; }
namespace W { const f = E.c; let g: E.D; }
const h = W.E.c;
