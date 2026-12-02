namespace N { export const k = 'a'; }
namespace N {
  interface I { [(() => k)()]: number; }
  type L = { [(function () { return k; })()]: string };
  type M = { [class { m() { return k; } }.name]: string };
  const v = k;
}
