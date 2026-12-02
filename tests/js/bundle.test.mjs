import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const schema = JSON.parse(readFileSync(join(root, 'node_modules', '@tauri-apps', 'cli', 'config.schema.json'), 'utf8'));

// Without bundle.windows.nsis.installerIcon the NSIS template never defines MUI_ICON, so
// setup.exe shows the NSIS default icon instead of the app's (tauri-bundler nsis/installer.nsi).
test('NSIS installer uses the app icon (bundle.windows.nsis.installerIcon)', () => {
  // the key as the installed CLI's schema names it (NsisConfig has additionalProperties: false)
  assert.ok('installerIcon' in schema.definitions.NsisConfig.properties);
  assert.ok('nsis' in schema.definitions.WindowsConfig.properties);
  const icon = conf.bundle?.windows?.nsis?.installerIcon;
  // the same .ico the app exe gets (bundle.icon), relative to src-tauri like bundle.icon
  const appIco = conf.bundle.icon.find((p) => p.endsWith('.ico'));
  assert.equal(icon, appIco);
  assert.ok(existsSync(join(root, 'src-tauri', icon)), icon);
});
