// A namespace in a class heritage comes before one in the class body in
// source order; SWC's namespace pass visits the body first.
namespace Gate {}
namespace Gate {}
class C extends (function () {
  namespace A { export const x = 1; }
  return Object;
})() {
  m() { namespace B { x; } }
}
