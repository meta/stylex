# Differences from the Babel plugin

Output matches `@stylexjs/babel-plugin` except in the cases below.

## Output

| Case | Reason |
|---|---|
| Formatting through `transformSync` (quotes on keys, whitespace, `_temp` names) | The output is spliced into the source, not printed by Babel. |
| Comments inside replaced calls | The replacement gets none, as with Babel's plugin. Which comments survive can differ. |
| Source maps for Flow files with `component`, `hook` or `match` and an `inputSourceMap` | The input map is composed in lowered coordinates. |
| Lines inside a multi-line `match` argument in expression position | The argument moves into an IIFE, as hermes-parser does it. |
| A shorthand that `legacy-expand-shorthands` splits (`margin`, `listStyle`...) set to an object with a `trim` method, `margin: {trim: () => '1px'}` or an `env` `String` object | Babel calls the method. The compiler treats every object as a value that is not text. |

## Babel crashes and bugs

| Case | Reason |
|---|---|
| `firstThatWorks('var(--a)', 10.25)` gives `var(--a,10.25)` | Babel crashes calling `startsWith` on the number. |
| A style key named like an `Object.prototype` method, `{toString: 4}` | Babel finds the prototype function and emits a broken rule. |
| A style read through `!` in TypeScript, `stylex.props(styles!.a)` | Babel removes the `styles` object that its output still reads. |
| A styles object read by name inside a props() call that stays for run time, `stylex.props(x.y, c ? styles : null)` | Babel removes the `styles` object that its output still reads. |
| `stylex.props(...Object.values(styles))` or `stylex.attrs(...Object.values(styles))` with static styles | Babel can remove the declaration while keeping the call. Rust folds the spread only for local styles used exclusively as direct arguments to `props` or `attrs`. Exports, aliases and other references keep both the declaration and the runtime spread. |
| A parameter shadows an import, style object or variable group | Rust resolves each identifier in its lexical scope. For example, `function f(props) { return props() }` calls the parameter even if the module imports `props`. |
| An immutable alias of a StyleX API | Rust follows bindings to their imports, including aliases of `when` and `types` helpers. Babel leaves some calls uncompiled. |
| Same-group references in `defineVars` | Rust tracks reads during evaluation. An unused branch such as `'red' ?? t.a` does not create a cycle. |
| `@babel/plugin-transform-modules-commonjs` before StyleX | Babel loses the export and leaves calls unfolded. The compiler runs first. |
| A getter in a `declare class` under hermes-parser without Flow stripping | Babel prints syntax no parser reads. |

## Other plugins in the same pass

The Babel plugin (`@stylexjs/rust-plugin/babel`) makes all of StyleX's changes at Program enter.
With other plugins in the pass, the JS works like the Babel plugin's output when that runs first,
in a pass of its own. CSS, metadata and class names are the same. The code can be shaped
differently.

| Case | Reason |
|---|---|
| A folded `props()` in JSX under a JSX transform: `{className: "x"}` instead of `_objectSpread({}, {className: "x"})` | Babel's plugin folds at Program exit, after the JSX transform. |
| Hoisted `_temp` objects stay `const`, a folded `class:` key keeps its quotes, temporaries get other names | The same timing. |
| Presets that rewrite StyleX arguments first (next/babel, the React Native preset) | The compiler runs before their visitors. |
| `babel-plugin-istanbul` | The file compiles before instrumentation, so coverage runs do not fail where builds pass. |
| `babel-plugin-react-compiler` | Calls fold before memoization, so the memo cache size differs. |
| A type cast around a style in `props()`, `(styles.a: any)` | The call folds. Its value is what the call returns at run time. |
| Styles only types refer to, with a type-stripping plugin in the pass | They stay in the output. |
| Two errors in one file | Babel reports the first its traversal meets, which can be another plugin's. |
| An earlier plugin in the pass edits the AST first | The file is printed and read again. Positions come from that print, so some lines and columns can be off. |

## Host values

| Case | Reason |
|---|---|
| Calling `Object.prototype` methods on a plain `env` object | Plain `env` objects cross as data. Reading them live would cost a round trip per read. |
| An `env` function that calls a file's arrow function after the transform | The syntax tree is gone by then, so it throws. |
| An `env` function using `this` | Rust rejects receiver-dependent functions before invoking them. Pass values explicitly as arguments so cached options cannot reuse a previous receiver. |
| An `env` function with side effects (a counter) in a `keyframes()` or `positionTry()` binding another API reads | The compiler can evaluate the binding again, so the function can run more often or in another order. |

## Syntax errors

| Case | Reason |
|---|---|
| The wording of syntax errors that are not StyleX's | They use oxc's or Flow's message. The line and column are Babel's. |
| Colors in the code frame of an imported file's syntax error | The frame is plain. Babel colors it on a terminal. |
| Some early errors in unusual TypeScript (declaration merging, labels or private names across a function) | They follow oxc's checker, which leaves them to TypeScript. |
| Other errors TypeScript raises and Babel does not (a class named `any`, a body in an ambient context, a redeclared import) | oxc raises them too. |
| Strict-mode errors in Flow files | Flow files follow hermes-parser, which does not raise them. |
| Syntax only hermes-parser reads in a Flow file: a repeated regex flag, `#x in o`, a redeclared type, a `constructor` field in a `declare class` | oxc and Flow's parser reject them. |
| A generic arrow without a comma in a `.tsx` file with JSX | oxc reads `<T>` as JSX, as TypeScript does. |
| A file with no StyleX use that does not parse | It is returned unchanged. The bundler reports the error. |
| A cross-file import with types and no Babel config | The compiler parses it anyway. It cannot read Babel config files. |
