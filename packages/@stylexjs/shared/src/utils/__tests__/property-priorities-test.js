/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import getPriority, {
  PSEUDO_CLASS_PRIORITIES,
  getPseudoClassPriority,
} from '../property-priorities';

describe('property-priorities', () => {
  test('assigns standard :focus-within and :focus-visible priorities above :hover', () => {
    expect(PSEUDO_CLASS_PRIORITIES[':hover']).toBe(130);
    expect(PSEUDO_CLASS_PRIORITIES[':focus-within']).toBe(140);
    expect(PSEUDO_CLASS_PRIORITIES[':focus']).toBe(150);
    expect(PSEUDO_CLASS_PRIORITIES[':focus-visible']).toBe(160);
    expect(PSEUDO_CLASS_PRIORITIES[':active']).toBe(170);

    expect(getPseudoClassPriority(':hover')).toBe(130);
    expect(getPseudoClassPriority(':focus-within')).toBe(140);
    expect(getPseudoClassPriority(':focus')).toBe(150);
    expect(getPseudoClassPriority(':focus-visible')).toBe(160);
    expect(getPseudoClassPriority(':active')).toBe(170);

    expect(getPriority(':focus-within')).toBeGreaterThan(getPriority(':hover'));
    expect(getPriority(':focus')).toBeGreaterThan(getPriority(':focus-within'));
    expect(getPriority(':focus-visible')).toBeGreaterThan(
      getPriority(':focus'),
    );
    expect(getPriority(':active')).toBeGreaterThan(
      getPriority(':focus-visible'),
    );
  });

  test('removes invalid camelCase :focusWithin and :focusVisible keys', () => {
    expect(PSEUDO_CLASS_PRIORITIES[':focusWithin']).toBeUndefined();
    expect(PSEUDO_CLASS_PRIORITIES[':focusVisible']).toBeUndefined();
  });

  test('pseudo-class priority keys use CSS spelling', () => {
    for (const key of Object.keys(PSEUDO_CLASS_PRIORITIES)) {
      expect(key).toMatch(/^:[a-z]+(?:-[a-z]+)*$/);
    }
  });

  test('assigns relational selector priorities for :focus-within and :focus-visible above :hover', () => {
    const hover = getPseudoClassPriority(':where(.x-marker:hover *)');
    const focusWithin = getPseudoClassPriority(
      ':where(.x-marker:focus-within *)',
    );
    const focus = getPseudoClassPriority(':where(.x-marker:focus *)');
    const focusVisible = getPseudoClassPriority(
      ':where(.x-marker:focus-visible *)',
    );

    expect(hover).toBe(11.3);
    expect(focusWithin).toBe(11.4);
    expect(focus).toBe(11.5);
    expect(focusVisible).toBe(11.6);
  });
});
