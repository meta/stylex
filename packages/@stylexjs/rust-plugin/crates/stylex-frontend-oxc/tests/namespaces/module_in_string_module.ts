declare module "lib" {
  namespace Inner { export const v: number; }
  namespace Inner { const w: typeof v; }
  global { interface Array<T> { extra: T } }
  export import X = Inner;
  export = Inner;
}
