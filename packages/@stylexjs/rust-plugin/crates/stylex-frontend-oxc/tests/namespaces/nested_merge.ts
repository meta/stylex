namespace A { export namespace B { export const x = 1; } }
namespace A { export namespace B { export const y = x; } const z = B.x; }
namespace A.B { const w = x + y; }
