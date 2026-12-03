namespace N { export const a = 1; }
namespace N { export function b() { return a; } export class C extends Object { x = a; } }
export default N;
export { N };
