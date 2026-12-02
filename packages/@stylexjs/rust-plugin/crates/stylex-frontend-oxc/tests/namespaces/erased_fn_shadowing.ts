namespace N { export const k = 'a'; export const p = 1; }
namespace N {
  interface I { [((p: number) => p + k)(1)]: number; }
  type L = { [(function (k: string) { return k; })('x')]: string };
  const v = p;
}
