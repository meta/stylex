namespace N { export type E = boolean; export type R = string; }
namespace N {
  type U<T> = T extends Array<infer E> ? E : never;
  type W<T> = T extends (x: infer R) => infer E ? [R, E] : E;
  type X = E;
}
