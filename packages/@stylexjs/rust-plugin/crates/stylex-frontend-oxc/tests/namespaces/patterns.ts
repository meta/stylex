namespace N { export const a = 1; }
namespace N {
  export const { b = a } = {} as any;
  function f({ c = a }: { c?: number }, [d = a]: number[] = []) { return c + d; }
  const g = ({ e = a }) => e;
  let [h = a] = [];
}
