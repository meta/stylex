namespace A.B.C { export const x = 1; }
namespace A.B.C { export const y = x; }
namespace A { export namespace B { export const z = C.x; const w = z; } }
namespace A.B { export const q = z + C.y; }
const outer = A.B.C.x;
