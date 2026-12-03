namespace N { export type U<T> = T extends Array<infer E> ? E : never; export const k = 1; }
namespace N { type V = U<string[]>; const j = k; type W<T> = T extends Promise<infer R> ? R : U<T>; }
