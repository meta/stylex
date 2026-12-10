// Folded builtins give what Node gives: long digit strings round to nearest, well-formed
// string methods, and Math methods this Node has.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function out(compile, expr) {
  try {
    const r = compile(H + `export const s = stylex.create({a: {content: '"' + String(${expr}) + '"'}});\n`);
    return r.metadata.stylex.map((x) => x[1].ltr);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'hex-string-past-2-53'(compile) {
    return out(compile, "Number('0x1000000000000081')");
  },
  'hex-strings-round-half-even'(compile) {
    return [out(compile, "Number('0x20000000000001')"), out(compile, "Number('0x20000000000003')"), out(compile, "Number('0b' + '1'.repeat(60))")];
  },
  'octal-string-long'(compile) {
    return out(compile, "Number('0o7777777777777777777777')");
  },
  'parse-int-long-decimal'(compile) {
    return out(compile, "Number.parseInt('900719925474099267')");
  },
  'parse-int-long-hex'(compile) {
    return out(compile, "parseInt('0x1000000000000081')");
  },
  'parse-int-radix-2'(compile) {
    return out(compile, "Number.parseInt('1'.repeat(70), 2)");
  },
  'parse-int-stops-at-junk'(compile) {
    return out(compile, "Number.parseInt('12345678901234567890123xyz')");
  },
  'is-well-formed'(compile) {
    return [out(compile, "'\\uD800'.isWellFormed()"), out(compile, "'ab'.isWellFormed()"), out(compile, "'\\uD83D\\uDE00'.isWellFormed()")];
  },
  'to-well-formed'(compile) {
    return out(compile, "'a\\uD800b'.toWellFormed().charCodeAt(1)");
  },
  'math-f16round'(compile) {
    return out(compile, 'Math.f16round(1.00048828125)');
  },
};
