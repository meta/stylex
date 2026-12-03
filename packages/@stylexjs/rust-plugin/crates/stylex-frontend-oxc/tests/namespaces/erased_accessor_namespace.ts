// A namespace inside an accessor body inside erased type syntax: SWC's
// getters and setters have a `Function`, so the type scopes are collected.
namespace N {}
namespace N {
  type T = {
    [({ get key() {
      namespace Inner { export const v = 1; }
      return "x" + Inner.v;
    } }).key]: number;
  };
  type U = {
    [({ set key(value: string) {
      namespace Other {}
    } }).key]: number;
  };
  export const t: T | U = {} as never;
}
export const read = N.t;
