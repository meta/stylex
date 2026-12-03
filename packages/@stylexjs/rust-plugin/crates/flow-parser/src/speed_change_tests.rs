//! Regression tests for the speed changes made when vendoring (see
//! PROVENANCE.md): token streams, errors, comments and the AST without node
//! comments, for inputs that reach the changed lexer paths and comment
//! attachment, against digests recorded with the parser before the changes
//! (facebook/flow 55c4b600 as vendored at stylex 8f31447d).

use dupe::Dupe;

use crate::ast;
use crate::ast_visitor::AstVisitor;
use crate::loc::Loc;
use crate::parser_env::ParseOptions;
use crate::parser_env::TokenSinkResult;

const CASES: &[&str] = &[
    // Blanks before tokens: spaces, tabs, `\n`, `\r\n`, `\r`, U+2028/9, NBSP.
    "a\n\t b\r\nc\rd\u{2028}e\u{2029} \u{a0}f\u{b}\u{c}g",
    "  \n\n\t\t;\n  ",
    "let x: number = 1;\n\t  type T = {| a: ?string |};",
    // Keywords and identifiers around the packed keyword tables.
    "async await break case catch class const continue debugger declare default delete do else enum export extends false finally for function if implements import in instanceof interface let match record new null of opaque package private protected public return static super switch this throw true try type typeof var void while with yield",
    "asyncx awaitt instanceofxxxxxx instanceofxxxxxxx interfaces x0123456789abcdef x0123456789abcdefg \\u0061sync \\u{61}wait caf\u{e9} \u{3b1}\u{3b2} $ _ $$_",
    "type T = any | bigint | bool | boolean | empty | mixed | never | number | string | symbol | void | undefined | unknown | null | true | false;",
    "type U = renders? A; type V = renders* B; type W = keyof X; type Y = typeof z; function f(x: mixed): x is number %checks { return true; }",
    "type L = anyx | numberish | stringy | readonlyy;",
    // JSX text, entities, `>` and `}` in text, line breaks, attribute strings.
    "<a>x &amp; y &#123; &#x7B; &bogus; &;> z\r\n  w\u{2028}v{1}</a>;",
    "<a b=\"x &amp; y\r\nz\" c='q &#34; \u{2028} r' d={1}>  \n  </a>;",
    "<a>}</a>; <b>></b>;",
    "<a>x > y } z</a>;",
    "<a><b>text with \u{e9} and \u{2029} and $</b>\n</a>;",
    "<a b=\"unterminated",
    // Templates: `$` without `{`, escapes, line breaks.
    "`a$b ${c} $${d}\\n\\` \r\n e\u{2028}f`;",
    "`unterminated $",
    "x = `${`${`$`}`}`;",
    // Comments, comment syntax markers, unterminated comments.
    "/* a *-/ b */ x; // c\u{2028}y; // d\r\ne /** e */ f /* \u{2029} */",
    "/*:: type T = number; */ const x /*: T */ = 1; /* flow-include type U = 2; */",
    "/* unterminated",
    "a // last line",
    // Comments where nodes would carry them, with rollbacks (arrows).
    "/* lead */ const f = /* a */ (/* b */ x /* c */, y) /* d */ => /* e */ x /* f */; // t\n",
    "const g = (x /* a */): /* b */ number /* c */ => x; h(/* c */ (a), /* d */ b /* e */,\n /* f */);",
    "const o = { /* a */ a: 1, /* b */ b, // c\n ...c /* d */ }; const [/* e */ p, , q /* f */] = r;",
    "if (a) /* x */ { b(); } /* y */ else /* z */ c(); // end\nswitch (d) { /* s */ case 1: /* t */ break; }",
    "class C /* a */ extends B /* b */ { /* c */ m() {} /* d */ static #p = 1; /* e */ }",
    "export default component C(/* a */ a: number, 'b' as b /* b */) renders R { return <div /* j */ />; }",
    "hook useX(/* a */ x) { return x; } enum E /* e */ { /* a */ A = 'a', /* b */ B }",
    "const m = match (x) { /* a */ 1 => 'a', /* b */ _ => 'b' };",
    "try { } catch /* a */ (e) { } finally /* b */ { }",
    // Invalid input.
    "const = ;",
    "a => { return",
    "<a></b>",
    "function (x) {} \u{0}",
];

/// The front end's options, with comment types on or off.
fn options(types_in_comments: bool, attach: bool) -> ParseOptions {
    ParseOptions {
        components: true,
        enums: true,
        pattern_matching: true,
        esproposal_decorators: true,
        types: true,
        ambiguous_types: true,
        enable_types_in_comments: types_in_comments,
        attach_comments: attach,
        ..ParseOptions::default()
    }
}

/// Removes every node's comments.
struct StripComments;

impl<'ast> AstVisitor<'ast, Loc, Loc, &'ast Loc, std::convert::Infallible> for StripComments {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }

    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn map_syntax_opt<Internal: Dupe>(
        &mut self,
        _syntax_opt: Option<&'ast ast::Syntax<Loc, Internal>>,
    ) -> Option<ast::Syntax<Loc, Internal>> {
        None
    }
}

fn fnv(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Digests of the tokens, the errors, the comment list and the AST without
/// node comments.
fn summary(source: &str, types_in_comments: bool, attach: bool) -> String {
    let mut tokens = String::new();
    let mut sink = |token: TokenSinkResult| tokens.push_str(&format!("{token:?}\n"));
    let (_, sink_errors) = crate::parse_program_without_file(
        false,
        Some(&mut sink),
        Some(options(types_in_comments, attach)),
        Ok(source),
    );
    let (program, errors) = crate::parse_program_without_file(
        false,
        None,
        Some(options(types_in_comments, attach)),
        Ok(source),
    );
    assert_eq!(format!("{sink_errors:?}"), format!("{errors:?}"), "{source:?}");
    let stripped = StripComments.map_program(&program);
    format!(
        "{} {} {} {}",
        fnv(&tokens),
        fnv(&format!("{errors:?}")),
        fnv(&format!("{:?}", program.all_comments)),
        fnv(&format!("{:?}", stripped.statements)),
    )
}

/// `summary` of each case with the parser before the changes, without and
/// then with comment types (comments attached: the only mode it had).
const BEFORE: [&str; 68] = [
    "d25aac2757cfdd5a 71b4a543cdf806af 09612b07b5ecb5a5 035f7eb1a7be2e3a",
    "b619b4f49b3e1b78 09612b07b5ecb5a5 09612b07b5ecb5a5 2ea2d1ee1e47e9b6",
    "d766102f4b6f47a0 09612b07b5ecb5a5 09612b07b5ecb5a5 880a8a6d08ea4a88",
    "93eb0f7c1d8b6791 331c870efe252ea0 09612b07b5ecb5a5 2230320b8431e87e",
    "4c76e7394ce8167d 07310942f5c8c754 09612b07b5ecb5a5 5e02f51195eac92d",
    "81d7136881ffd291 09612b07b5ecb5a5 09612b07b5ecb5a5 343f30c91b5182fe",
    "2a9c83952b9d7980 d971b8abfbdce2c9 09612b07b5ecb5a5 32adaea987db133c",
    "5cff414ba02f70a2 09612b07b5ecb5a5 09612b07b5ecb5a5 45f14dfd031c77db",
    "d18548349a8959da 09612b07b5ecb5a5 09612b07b5ecb5a5 34983f71ffca0caa",
    "f8d44008a0becd74 09612b07b5ecb5a5 09612b07b5ecb5a5 bb176d4f51d1fc46",
    "16c6704ce40bf83f 4979d71579c8358b 09612b07b5ecb5a5 7b158553a88cc72d",
    "511c258128a528b5 09612b07b5ecb5a5 09612b07b5ecb5a5 5a55cab0c5a9257f",
    "2b8fdfabdfdf4a7d 09612b07b5ecb5a5 09612b07b5ecb5a5 dc0e662169f9da8d",
    "1a44ec8ce10ad0b1 498e4f987f008489 09612b07b5ecb5a5 fc49938debea9a84",
    "8b6a8ff614e7b940 09612b07b5ecb5a5 09612b07b5ecb5a5 35b9f6e2c27f9b7d",
    "3fd9f0debd44e666 8f148fc3f40e7ec8 09612b07b5ecb5a5 f0e52cf5db7692cc",
    "74bfc489a6283d0f 09612b07b5ecb5a5 09612b07b5ecb5a5 293c45dac2c221d1",
    "9fa602eb1cc40e2f 7f97b7add21aa953 718b92190cce16cc e22c5c234b80289f",
    "282454317f46d37f 09612b07b5ecb5a5 c0e9cb613331f318 888155d640e2f2f6",
    "cbf29ce484222325 8f148fc3f40e7ec8 7e7ba741fe56a051 09612b07b5ecb5a5",
    "e7ef5ee49b86f0b6 09612b07b5ecb5a5 d8bba10110d2d79b 859149068cad7f39",
    "dcbe54313871cbc5 09612b07b5ecb5a5 397b0b6cb588a35c d23dc9469120004e",
    "50766d10b0c78831 09612b07b5ecb5a5 7e89f4ec90401c81 4c78bb4aad88632f",
    "9887100d33eb2fa4 09612b07b5ecb5a5 4727c603a895568f a49e1b468c338926",
    "ba9f867a460f1438 09612b07b5ecb5a5 3aaf9a16af394e4d 3d2ee3a4390a3d7d",
    "661def6d8a08e588 09612b07b5ecb5a5 6b69aef7d4981d31 12a33fd1aa4aa80a",
    "3a845dc8851c7433 09612b07b5ecb5a5 3a6983152c422232 53f76311a266b600",
    "24309e3ddf92cbf3 09612b07b5ecb5a5 1a9f694639076fe3 9208c871bbe5b5fb",
    "3173554135b43752 09612b07b5ecb5a5 c185a2eef9118374 f3123405df0bce4d",
    "87069eb4d4647256 09612b07b5ecb5a5 71598cdb8c858fc8 d5556145dbae39b3",
    "06c108c0562991be bc68e3aba697ce26 09612b07b5ecb5a5 52e460fe84cceca1",
    "61b8769e89bb62c3 dc6c3f4b71108e85 09612b07b5ecb5a5 acaf3eecf0379d91",
    "338bcdb49da54995 2f7ad2c631ae2bf1 09612b07b5ecb5a5 79a67c4ff58b6946",
    "627adfa7570c8fb5 8c8ca08f7d4164cc 09612b07b5ecb5a5 f2981da24ba11d7e",
    "d25aac2757cfdd5a 71b4a543cdf806af 09612b07b5ecb5a5 035f7eb1a7be2e3a",
    "b619b4f49b3e1b78 09612b07b5ecb5a5 09612b07b5ecb5a5 2ea2d1ee1e47e9b6",
    "d766102f4b6f47a0 09612b07b5ecb5a5 09612b07b5ecb5a5 880a8a6d08ea4a88",
    "93eb0f7c1d8b6791 331c870efe252ea0 09612b07b5ecb5a5 2230320b8431e87e",
    "4c76e7394ce8167d 07310942f5c8c754 09612b07b5ecb5a5 5e02f51195eac92d",
    "81d7136881ffd291 09612b07b5ecb5a5 09612b07b5ecb5a5 343f30c91b5182fe",
    "2a9c83952b9d7980 d971b8abfbdce2c9 09612b07b5ecb5a5 32adaea987db133c",
    "5cff414ba02f70a2 09612b07b5ecb5a5 09612b07b5ecb5a5 45f14dfd031c77db",
    "d18548349a8959da 09612b07b5ecb5a5 09612b07b5ecb5a5 34983f71ffca0caa",
    "f8d44008a0becd74 09612b07b5ecb5a5 09612b07b5ecb5a5 bb176d4f51d1fc46",
    "16c6704ce40bf83f 4979d71579c8358b 09612b07b5ecb5a5 7b158553a88cc72d",
    "511c258128a528b5 09612b07b5ecb5a5 09612b07b5ecb5a5 5a55cab0c5a9257f",
    "2b8fdfabdfdf4a7d 09612b07b5ecb5a5 09612b07b5ecb5a5 dc0e662169f9da8d",
    "1a44ec8ce10ad0b1 498e4f987f008489 09612b07b5ecb5a5 fc49938debea9a84",
    "8b6a8ff614e7b940 09612b07b5ecb5a5 09612b07b5ecb5a5 35b9f6e2c27f9b7d",
    "3fd9f0debd44e666 8f148fc3f40e7ec8 09612b07b5ecb5a5 f0e52cf5db7692cc",
    "74bfc489a6283d0f 09612b07b5ecb5a5 09612b07b5ecb5a5 293c45dac2c221d1",
    "9fa602eb1cc40e2f 7f97b7add21aa953 718b92190cce16cc e22c5c234b80289f",
    "27b1163f6e9f2f5f 09612b07b5ecb5a5 09612b07b5ecb5a5 082da6e511d56124",
    "cbf29ce484222325 8f148fc3f40e7ec8 7e7ba741fe56a051 09612b07b5ecb5a5",
    "e7ef5ee49b86f0b6 09612b07b5ecb5a5 d8bba10110d2d79b 859149068cad7f39",
    "dcbe54313871cbc5 09612b07b5ecb5a5 397b0b6cb588a35c d23dc9469120004e",
    "50766d10b0c78831 09612b07b5ecb5a5 7e89f4ec90401c81 4c78bb4aad88632f",
    "9887100d33eb2fa4 09612b07b5ecb5a5 4727c603a895568f a49e1b468c338926",
    "ba9f867a460f1438 09612b07b5ecb5a5 3aaf9a16af394e4d 3d2ee3a4390a3d7d",
    "661def6d8a08e588 09612b07b5ecb5a5 6b69aef7d4981d31 12a33fd1aa4aa80a",
    "3a845dc8851c7433 09612b07b5ecb5a5 3a6983152c422232 53f76311a266b600",
    "24309e3ddf92cbf3 09612b07b5ecb5a5 1a9f694639076fe3 9208c871bbe5b5fb",
    "3173554135b43752 09612b07b5ecb5a5 c185a2eef9118374 f3123405df0bce4d",
    "87069eb4d4647256 09612b07b5ecb5a5 71598cdb8c858fc8 d5556145dbae39b3",
    "06c108c0562991be bc68e3aba697ce26 09612b07b5ecb5a5 52e460fe84cceca1",
    "61b8769e89bb62c3 dc6c3f4b71108e85 09612b07b5ecb5a5 acaf3eecf0379d91",
    "338bcdb49da54995 2f7ad2c631ae2bf1 09612b07b5ecb5a5 79a67c4ff58b6946",
    "627adfa7570c8fb5 8c8ca08f7d4164cc 09612b07b5ecb5a5 f2981da24ba11d7e",
];

#[test]
fn speed_changes_keep_tokens_errors_comments_and_nodes() {
    for (pass, types_in_comments) in [false, true].into_iter().enumerate() {
        for (index, source) in CASES.iter().enumerate() {
            let before = BEFORE[pass * CASES.len() + index];
            for attach in [true, false] {
                assert_eq!(
                    summary(source, types_in_comments, attach),
                    before,
                    "{source:?} (comment types {types_in_comments}, attached {attach})"
                );
            }
        }
    }
}

/// Without attachment, no node carries comments.
#[test]
fn unattached_comments_leave_nodes_bare() {
    for source in CASES {
        let (program, _) = crate::parse_program_without_file(
            false,
            None,
            Some(options(false, false)),
            Ok(source),
        );
        let stripped = StripComments.map_program(&program);
        assert_eq!(
            format!("{:?}", program.statements),
            format!("{:?}", stripped.statements),
            "{source:?}"
        );
    }
}
