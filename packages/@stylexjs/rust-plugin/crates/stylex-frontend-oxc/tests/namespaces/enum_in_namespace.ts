namespace N { export enum E { A, B = A } export const enum CE { X = 1 } }
namespace N { const x = E.A; enum F { B = E.A, C = B } const y = CE.X; }
