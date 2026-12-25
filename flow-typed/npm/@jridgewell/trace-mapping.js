/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

declare module '@jridgewell/trace-mapping' {
  declare export type SourceMapSegment =
    | [number]
    | [number, number, number, number]
    | [number, number, number, number, number];

  declare export class TraceMap {
    +sources: $ReadOnlyArray<string | null>;
    +resolvedSources: $ReadOnlyArray<string>;
    constructor(map: string | { +[string]: unknown }): void;
  }

  // Also accepts maps with `sections`.
  declare export class AnyMap extends TraceMap {}

  declare export function traceSegment(
    map: TraceMap,
    line: number,
    column: number,
  ): SourceMapSegment | null;
}
