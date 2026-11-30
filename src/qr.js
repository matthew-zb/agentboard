// SVG for a QR code (phone login, remote spec §5.2). The markup comes from the module matrix only
// (fixed tags + numbers), never from the text — safe to put into innerHTML.
// Encoder: qrcode-generator (MIT, Kazuhiko Arase), vendored by scripts/vendor.mjs.
import qrcode from './vendor/qrcode.mjs';

const QUIET = 4; // quiet zone, in modules, on every side

export function qrSvg(text) {
  const q = qrcode(0, 'M'); // version: smallest that fits; error correction M (~15 %)
  q.addData(text);
  q.make();
  const n = q.getModuleCount();
  let d = '';
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) if (q.isDark(r, c)) d += `M${c + QUIET} ${r + QUIET}h1v1h-1z`;
  const size = n + QUIET * 2;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" shape-rendering="crispEdges"><rect width="${size}" height="${size}" fill="#fff"/><path d="${d}" fill="#000"/></svg>`;
}
