namespace UI { export const Button = () => <button />; export function Label() { return <span />; } }
namespace UI { export const Panel = () => <div><Button /><Label /></div>; }
const el = <UI.Panel />;
import B = UI.Button;
const el2 = <B />;
