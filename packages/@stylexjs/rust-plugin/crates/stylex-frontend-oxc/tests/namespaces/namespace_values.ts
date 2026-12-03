namespace N { export let counter = 0; export function inc() { counter++; return counter; } }
namespace N { counter += 1; inc(); export var v = counter; }
namespace N { v = 2; }
