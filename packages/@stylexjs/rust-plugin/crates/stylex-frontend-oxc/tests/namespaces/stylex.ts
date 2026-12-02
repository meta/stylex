import * as stylex from '@stylexjs/stylex';
namespace Theme { export const colors = { red: 'red', blue: 'blue' }; }
namespace Theme { export const styles = stylex.create({ root: { color: colors.red } }); }
export const s = Theme.styles;
