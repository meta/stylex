declare module "m" {
  export const v: number;
  export function f(): void;
  const w: typeof v;
  export { w };
}
declare module "m" { export const u: typeof v; export function g(): typeof f; }
declare module "other";
const v = 1;
export const outer = v;
