declare global {
  interface Window { a: number }
  const g: number;
  namespace G { const h: number; }
}
namespace N { export const h = g; }
namespace N { const k = h + g; }
export {};
