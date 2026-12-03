//! Compiles on one thread keep answers across files; an earlier file must not change a later
//! file's output.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

/// In the first file, `'content:sfoo': 'red'` and `content: 'foo:sred'` share a key in the
/// file's value cache, so the second reads the first's value. The next file compiles
/// `content: 'foo:sred'` afresh.
#[test]
fn an_earlier_file_does_not_change_a_later_rule() {
    let options = StyleXTransformOptions::default();
    let first = "import * as stylex from '@stylexjs/stylex';const s=stylex.create({root:{'content:sfoo':'red',content:'foo:sred'}});use(s);";
    let second = "import * as stylex from '@stylexjs/stylex';const s=stylex.create({root:{content:'foo:sred'}});use(s);";
    let alone = std::thread::spawn(move || {
        transform_source(second, "/review/B.tsx", &StyleXTransformOptions::default()).unwrap()
    })
    .join()
    .unwrap();
    transform_source(first, "/review/A.tsx", &options).unwrap();
    let after = transform_source(second, "/review/B.tsx", &options).unwrap();
    assert_eq!(
        after.metadata_stylex[0].1.ltr,
        ".x1xw8p4p{content:\"foo:sred\"}"
    );
    assert_eq!(after, alone);
}
