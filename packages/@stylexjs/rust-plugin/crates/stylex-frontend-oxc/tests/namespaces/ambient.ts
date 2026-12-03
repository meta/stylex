declare namespace D { const a: number; function f(): void; namespace Inner { const b: number; } }
declare namespace D { const c: typeof a; let g: typeof f; const d: typeof Inner.b; }
let e: typeof D.a;
