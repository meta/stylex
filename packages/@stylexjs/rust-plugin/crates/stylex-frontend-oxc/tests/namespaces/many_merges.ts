namespace M { export const a = 1; }
namespace M { export const b = a; }
namespace M { export const c = a + b; }
namespace M { export const d = c; namespace M { export const e = d; } const f = M.e; }
interface M { x: number }
