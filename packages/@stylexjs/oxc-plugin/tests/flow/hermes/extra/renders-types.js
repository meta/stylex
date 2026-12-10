// @flow
import * as stylex from '@stylexjs/stylex';
import * as React from 'react';
type A = renders Foo;
type B = renders? Foo;
type C = renders* Foo;
component Foo() renders? Bar { return null; }
component Baz() renders* Bar { return [<Bar />]; }
declare component Q() renders Bar;
