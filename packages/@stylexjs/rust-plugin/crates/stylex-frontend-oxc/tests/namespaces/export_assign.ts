namespace N { export const a = 1; }
namespace N { export const b = a; }
import a = N.a;
const c = a;
export = N;
