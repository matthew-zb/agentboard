import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// pane.js fitRemote calls xterm's private `term._core._syncTextArea()` after a remote font change
// (xterm 6.0.0 moves its hidden IME textarea only on cursor moves). This guard fails when the
// vendored xterm changes, so the private hook is re-checked on every upgrade.
test('vendored xterm is 6.0.0 and still has the private textarea sync fitRemote relies on', () => {
  const pkg = JSON.parse(readFileSync(new URL('../../package.json', import.meta.url), 'utf8'));
  assert.equal(pkg.devDependencies['@xterm/xterm'], '6.0.0', 're-check pane.js syncTextArea before upgrading');
  const src = readFileSync(new URL('../../src/vendor/xterm.mjs', import.meta.url), 'utf8');
  assert.match(src, /export\{(\w+) as Terminal\}/);
  const terminal = /export\{(\w+) as Terminal\}/.exec(src)[1];
  // public Terminal keeps the core as `_core`, and the core defines `_syncTextArea()`
  assert.match(src, new RegExp(`${terminal.replace('$', '\\$')}=class extends \\w+\\{constructor\\(\\w+\\)\\{super\\(\\),this\\._core=`));
  assert.match(src, /_syncTextArea\(\)\{if\(!this\.textarea/);
});
