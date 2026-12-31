// Build the addon and put it, with the shared library, in this platform's package.
// The library comes from `cargo build --release -p vocal-mage-ffi`, or from VOCAL_MAGE_LIB_DIR.
'use strict';
const { spawnSync } = require('node:child_process');
const { copyFileSync } = require('node:fs');
const { join, resolve } = require('node:path');

const libDir = resolve(process.env.VOCAL_MAGE_LIB_DIR ?? join(__dirname, '../../target/release'));
const library = { linux: 'libvocal_mage.so', darwin: 'libvocal_mage.dylib', win32: 'vocal_mage.dll' }[process.platform];

// `node` by name: under `bun run`, process.execPath is Bun.
const { status } = spawnSync('node', [require.resolve('node-gyp/bin/node-gyp.js'), 'rebuild'], {
  cwd: __dirname,
  stdio: 'inherit',
  env: { ...process.env, VOCAL_MAGE_LIB_DIR: libDir.replaceAll('\\', '/') },
});
if (status !== 0) process.exit(status ?? 1);

const out = join(__dirname, 'npm', `${process.platform}-${process.arch}`);
copyFileSync(join(__dirname, 'build/Release/addon.node'), join(out, 'addon.node'));
copyFileSync(join(libDir, library), join(out, library));
