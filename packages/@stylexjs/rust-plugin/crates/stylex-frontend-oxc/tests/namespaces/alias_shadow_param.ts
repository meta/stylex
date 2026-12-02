namespace N { export type T = number; }
function outer(T: string) {
  return T;
}
namespace M { import T = N.T; let a: T; const b = T; function f(T: number) { return T; } }
const T = 1;
namespace K { import T = N.T; const c = T; }
