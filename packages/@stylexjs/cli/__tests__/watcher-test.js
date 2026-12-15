/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

import watchman from 'fb-watchman';
import { startWatcher } from '../src/watcher';

jest.mock('fb-watchman', () => ({ Client: jest.fn() }));

describe('watch mode', () => {
  afterEach(() => {
    process.exitCode = undefined;
    jest.restoreAllMocks();
  });

  test('stops with an error when watchman cannot watch the input', () => {
    const end = jest.fn();
    watchman.Client.mockImplementation(() => ({
      capabilityCheck: (_options, callback) => callback(null, {}),
      command: (_command, callback) => callback(new Error('cannot watch')),
      on: () => {},
      end,
    }));
    jest.spyOn(console, 'error').mockImplementation(() => {});

    startWatcher({ input: '/project/src' });

    expect(end).toHaveBeenCalled();
    expect(process.exitCode).toBe(1);
  });
});
