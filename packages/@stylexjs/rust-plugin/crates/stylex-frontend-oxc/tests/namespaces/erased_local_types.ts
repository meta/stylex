namespace N { export const k = 'a'; export type T = 1; }
namespace N {
  let x: { [(() => { type T = 2; let y: T = 2; return y; })()]: T };
}
