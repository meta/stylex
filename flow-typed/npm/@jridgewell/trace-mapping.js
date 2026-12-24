/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

declare module '@jridgewell/trace-mapping' {
  declare export class TraceMap {
    constructor(map: string | { +[string]: unknown }): void;
  }

  declare export function originalPositionFor(
    map: TraceMap,
    needle: { +line: number, +column: number, ... },
  ): {
    +source: string | null,
    +line: number | null,
    +column: number | null,
    +name: string | null,
  };
}
