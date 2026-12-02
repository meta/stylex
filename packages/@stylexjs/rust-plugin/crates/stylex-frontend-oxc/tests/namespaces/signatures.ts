namespace N { export const key = 'k'; export type T = number; }
namespace N {
  type L = { [key]: T };
  interface J { [key](): T; get [key](): T; set [key](v: T); (a: T): T; new (b: T): J; }
  type F = (this: J, x: T, ...rest: T[]) => typeof key;
  let fn: <U extends T>(u: U) => U;
}
