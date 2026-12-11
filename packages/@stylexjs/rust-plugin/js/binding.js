'use strict';
// Loads the native addon: the prebuilt @stylexjs/rust-plugin-<platform> package npm installed
// for this machine, else js/stylex_oxc.node from a source build (`yarn build`). OXS_ADDON, a path
// to an addon, overrides both.
const fs = require('node:fs');
const path = require('node:path');

// The platform packages, published by the release workflow (scripts/npm-packages.cjs).
const PLATFORMS = [
  'darwin-arm64',
  'darwin-x64',
  'linux-arm64-gnu',
  'linux-arm64-musl',
  'linux-x64-gnu',
  'linux-x64-musl',
  'win32-arm64-msvc',
  'win32-x64-msvc',
];

function isMusl() {
  // musl's ldd says so. Without one, glibc reports its version in the process report.
  try {
    return fs.readFileSync('/usr/bin/ldd', 'utf8').includes('musl');
  } catch {}
  const report = process.report && typeof process.report.getReport === 'function' ? process.report.getReport() : null;
  return report != null && !report.header.glibcVersionRuntime;
}

function platform() {
  const { platform: os, arch } = process;
  if (os === 'linux') return `linux-${arch}-${isMusl() ? 'musl' : 'gnu'}`;
  if (os === 'win32') return `win32-${arch}-msvc`;
  return `${os}-${arch}`;
}

function load() {
  if (process.env.OXS_ADDON) return require(process.env.OXS_ADDON);
  const name = platform();
  const pkg = `@stylexjs/rust-plugin-${name}`;
  try {
    return require(`${pkg}/stylex_oxc.node`);
  } catch (e) {
    if (e.code !== 'MODULE_NOT_FOUND') throw e;
  }
  const local = path.join(__dirname, 'stylex_oxc.node');
  if (fs.existsSync(local)) return require(local);
  throw new Error(
    PLATFORMS.includes(name)
      ? `@stylexjs/rust-plugin: the native addon for ${name} is missing. Install ${pkg}, or reinstall without --omit=optional.`
      : `@stylexjs/rust-plugin: there is no prebuilt native addon for ${name}.`,
  );
}

module.exports = load();
