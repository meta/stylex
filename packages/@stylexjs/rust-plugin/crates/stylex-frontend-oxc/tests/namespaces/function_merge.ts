function F() { return F.x; }
namespace F { export const x = 1; }
namespace F { const y = x; export function g() { return y + x; } }
const z = F.g();
