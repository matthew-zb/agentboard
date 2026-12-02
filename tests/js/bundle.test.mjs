import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
// The installed CLI's schema is only there after `npm ci`; the CI js job runs without it
// (tests/js import only node: built-ins and the committed src/vendor).
const schemaPath = join(root, 'node_modules', '@tauri-apps', 'cli', 'config.schema.json');

// Without bundle.windows.nsis.installerIcon the NSIS template never defines MUI_ICON, so
// setup.exe shows the NSIS default icon instead of the app's (tauri-bundler nsis/installer.nsi).
test('NSIS installer uses the app icon (bundle.windows.nsis.installerIcon)', () => {
  const icon = conf.bundle?.windows?.nsis?.installerIcon;
  // the same .ico the app exe gets (bundle.icon), relative to src-tauri like bundle.icon
  const appIco = conf.bundle.icon.find((p) => p.endsWith('.ico'));
  assert.equal(icon, appIco);
  assert.ok(existsSync(join(root, 'src-tauri', icon)), icon);
});

test('installerIcon is the key the installed CLI schema names (NsisConfig has additionalProperties: false)', {
  skip: !existsSync(schemaPath) && 'no node_modules/@tauri-apps/cli (run npm ci)',
}, () => {
  const schema = JSON.parse(readFileSync(schemaPath, 'utf8'));
  assert.ok('installerIcon' in schema.definitions.NsisConfig.properties);
  assert.ok('nsis' in schema.definitions.WindowsConfig.properties);
});
