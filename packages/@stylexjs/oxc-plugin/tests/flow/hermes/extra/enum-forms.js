// @flow
import * as stylex from '@stylexjs/stylex';
enum A {X, Y}
enum B of string {X = 'x', Y = 'y'}
enum C of number {X = 1, Y = 2}
enum D of symbol {X, Y}
enum E {X, Y, ...}
export enum F of boolean {T = true, F = false}
const v = A.X;
