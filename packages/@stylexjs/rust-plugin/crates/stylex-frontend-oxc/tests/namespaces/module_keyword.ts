module M { export const a = 1; }
module M { const b = a; }
declare module Amb { export const c: number; }
declare module Amb { const d: typeof c; }
