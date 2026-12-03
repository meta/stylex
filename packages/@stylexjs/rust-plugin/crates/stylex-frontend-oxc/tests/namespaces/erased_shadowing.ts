namespace N { export type T = number; export const p = 1; export type K = string; export type E = boolean; }
namespace N {
  type F<T> = T[];
  interface I<T> { x: T; m<K>(k: K): T; }
  type G = (p: string) => typeof p;
  type H = new (T: string) => T;
  type M = { [K in 'a' | 'b']: K };
  let s: { (p: number): typeof p };
  function f<T>(t: T): T { return t; }
  class C<T> { v!: T; }
}
