namespace N { export type T = number; export const k = 'a'; }
namespace N {
  type L = { [(<T,>(t: T): T => t)(k)]: T };
  interface J { [(function <T>(t: T) { let u: T = t; return u; })(k)]: T }
}
