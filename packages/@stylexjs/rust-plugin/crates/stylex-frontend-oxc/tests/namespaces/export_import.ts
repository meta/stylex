namespace N { export const v = 1; export interface I { a: number } }
namespace P { export import Q = N; }
namespace P { const r = Q.v; let i: Q.I; }
const s = P.Q.v;
