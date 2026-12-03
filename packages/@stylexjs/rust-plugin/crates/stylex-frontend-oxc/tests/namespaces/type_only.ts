namespace T { export type A = string; export interface I { a: A } }
namespace T { export type B = A; let i: I; export type C<U extends A = A> = { [K in A]: U }; }
let t: T.A;
type D = typeof T;
let q: T.C;
