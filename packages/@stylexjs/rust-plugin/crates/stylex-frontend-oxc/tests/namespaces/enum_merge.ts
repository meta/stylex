enum E { A, B, C = A }
namespace E { export const D = A; export function f() { return B; } }
namespace E { const d = D + f(); }
enum E { F = 3, G = F }
const e = E.A + E.D;
