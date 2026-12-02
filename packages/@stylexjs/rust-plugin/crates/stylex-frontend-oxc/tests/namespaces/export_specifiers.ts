namespace S {
  const a = 1;
  function b() { return a; }
  export { a, b as c };
}
namespace S { const d = a; const e = c(); const f = b; }
const g = S.a;
