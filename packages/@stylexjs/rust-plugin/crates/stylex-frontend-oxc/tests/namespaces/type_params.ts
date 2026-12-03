namespace N { export type T = number; export const v = 1; }
namespace N {
  function f<U extends T = T>(u: U): U { return u; }
  class G<V extends T> { m<W extends V>(w: W): T { return v; } }
  type H<X = T> = X | T;
  interface I<Y extends T> extends Array<Y> { z: T }
  let m: { [K in T & string]: K };
}
