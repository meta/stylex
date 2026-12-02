namespace N { export const dec = (x: any) => x; }
namespace N {
  @dec class C { @dec m(@dec p: number) {} @dec p = dec; constructor(@dec private q: number) {} }
}
