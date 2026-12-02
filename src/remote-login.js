// Remote login page (remote spec §5.2): token → POST /auth → session cookie → reload.
export function authErrorText(status, body) {
  if (!status) return '서버에 연결할 수 없습니다';
  if (body && body.error) return body.error;
  if (status === 429) return '잠시 뒤 다시 시도하세요';
  if (status === 403) return '이 주소에서는 접속할 수 없습니다';
  return `접속하지 못했습니다(${status})`;
}

/** `#t=<64 lowercase hex>` (the phone-login QR, spec §5.2) → the token; anything else → null. */
export function tokenFromHash(hash) {
  const m = /^#t=([0-9a-f]{64})$/.exec(hash || '');
  return m ? m[1] : null;
}

async function login(token) {
  const err = document.getElementById('e');
  err.textContent = '';
  let status = 0;
  let body = null;
  try {
    const res = await fetch('/auth', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ token }),
    });
    status = res.status;
    if (status === 204) {
      location.reload();
      return;
    }
    body = await res.json().catch(() => null);
  } catch (_) {
    status = 0;
  }
  err.textContent = authErrorText(status, body);
}

const form = globalThis.document && document.getElementById('f');
if (form) {
  form.addEventListener('submit', (ev) => {
    ev.preventDefault();
    login(document.getElementById('t').value.trim());
  });
  // QR: take the token from the fragment, wipe it from the address bar and history first
  const qr = tokenFromHash(location.hash);
  if (qr) {
    history.replaceState(null, '', location.pathname + location.search);
    login(qr);
  }
}
