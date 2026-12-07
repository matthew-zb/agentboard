// Keyboard-driven overlays: number picker, command palette, list picker, new-tab wizard, confirm,
// text prompt, error list, toast. One overlay at a time; while one is open it owns the keyboard
// through the key router's modal hook (no app shortcut fires underneath). Esc cancels.
// Pure logic lives in overlay-logic.js / fuzzy.js. No top-level DOM access (Node-importable).
import * as api from './api.js';
import { fuzzyRank } from './fuzzy.js';
import {
  PICK_TIMEOUT_MS,
  TOAST_MS,
  pickerKey,
  listMove,
  dirChoices,
  newTabFlow,
  confirmKey,
  docPickerRows,
  docEmptyText,
  docPickerTitle,
  looksLikePath,
  pathText,
  paletteSearchText,
} from './overlay-logic.js';

const cfg = {
  /** router.pushModal(fn) -> token / router.popModal(token): a stack, copy mode may sit below. */
  pushModal() {
    return null;
  },
  popModal() {},
  /** Give DOM focus back to the focused pane after the last overlay closed. */
  restoreFocus() {},
  /** Send CreateTab; resolves true on success, false after the error was toasted. */
  createTab: async () => false,
  /** Wizard "Manager": resolves true on success, false after toasting the error. */
  createManager: async () => false,
};

/** `{pushModal(fn) → token, popModal(token), restoreFocus(), createTab(cmd) → Promise<bool>,
 * createManager({name, dir}) → Promise<bool>}` (set by app.js). */
export function configureOverlays(c) {
  Object.assign(cfg, c);
}

let active = null; // {cancel()} of the open overlay
let epoch = 0; // bumped by closeOverlays: multi-step flows stop when it changes

export function overlayOpen() {
  return active !== null;
}

/** Close the open overlay (its promise resolves as cancelled) and stop running flows. */
export function closeOverlays() {
  epoch++;
  if (active) active.cancel();
}

/** `alive()` for a multi-step flow: false once closeOverlays ran after this call. */
export function flowGuard() {
  const e0 = epoch;
  return () => epoch === e0;
}

function h(tag, cls, text) {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  if (text != null) el.textContent = text;
  return el;
}

/**
 * Open an overlay. `build(finish, onCleanup)` creates the DOM and returns
 * `{onKey(e) → consumed?, cancelValue}`. Opening closes the previous overlay.
 */
function open(build) {
  if (active) active.cancel();
  return new Promise((resolve) => {
    const cleanups = [];
    let done = false;
    let spec = null;
    let token = null;
    const entry = { cancel: () => finish(spec ? spec.cancelValue : null) };
    function finish(value) {
      if (done) return;
      done = true;
      if (token !== null) cfg.popModal(token);
      if (active === entry) active = null;
      for (const f of cleanups.splice(0)) {
        try {
          f();
        } catch (_) {}
      }
      resolve(value);
      // A follow-up overlay (next wizard step) opens in a microtask; only refocus the pane when
      // nothing replaced this one.
      setTimeout(() => {
        if (!active) cfg.restoreFocus();
      }, 0);
    }
    active = entry;
    try {
      spec = build(finish, (f) => cleanups.push(f));
    } catch (err) {
      console.error('[agentboard] overlay', err);
      finish(null);
      return;
    }
    if (!done) token = cfg.pushModal((e) => (done ? false : spec.onKey(e))); // build may have finished
  });
}

/** `open` for an overlay built in another module (figview.js: the full-screen figure viewer). */
export { open as openOverlay };

/** Backdrop + centred box. A mousedown on the backdrop cancels. */
function dialog(cls, onOutside) {
  const back = h('div', 'ov-backdrop');
  const box = h('div', `ov-box ${cls}`);
  box.tabIndex = -1;
  back.appendChild(box);
  back.addEventListener('mousedown', (e) => {
    if (e.target === back) {
      e.preventDefault();
      onOutside();
    }
  });
  document.body.appendChild(back);
  return { back, box };
}

/**
 * A free-form overlay for another module (the break-time game, game.js): backdrop + centred box
 * of class `cls`, owning the keyboard like the overlays here. `build(box, finish, onCleanup)` fills
 * the box and returns `{onKey(e) → true | false | null, cancelValue}` (null passes an app chord
 * on). A mousedown on the backdrop does nothing: it closes by its own keys or closeOverlays().
 */
export function openPanel(cls, build) {
  return open((finish, onCleanup) => {
    const { back, box } = dialog(cls, () => {});
    onCleanup(() => back.remove());
    return build(box, finish, onCleanup);
  });
}

const isEnter = (e) => e.code === 'Enter' || e.code === 'NumpadEnter';
const composing = (e) => e.isComposing || e.keyCode === 229;

// ---------------------------------------------------------------- number picker

/**
 * Big numbers 1..9 over each target; resolves `{id}` (number), `{dir}` (hjkl, when allowHjkl),
 * `{key}` ('\\' / '-', when in extraKeys) or null (Esc, a click, or PICK_TIMEOUT_MS without
 * input). Other keys are swallowed (they restart the timer).
 */
export function pickNumber(targets, { allowHjkl = false, extraKeys = [] } = {}) {
  const shown = targets.slice(0, 9);
  return open((finish, onCleanup) => {
    const layer = h('div', 'pick-layer');
    layer.tabIndex = -1; // DOM focus leaves the terminal: no IME text can reach the PTY
    shown.forEach((t, i) => {
      const r = t.el.getBoundingClientRect();
      const frame = h('div', 'pick-target');
      Object.assign(frame.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
      frame.appendChild(h('div', 'pick-label', String(i + 1)));
      layer.appendChild(frame);
    });
    const help = ['숫자: 선택'];
    if (allowHjkl) help.push('h/j/k/l: 방향');
    if (extraKeys.length) help.push(`${extraKeys.join(' ')}: 새 그룹`);
    help.push('Esc: 취소');
    layer.appendChild(h('div', 'pick-help', help.join(' · ')));
    document.body.appendChild(layer);
    layer.focus({ preventScroll: true });

    let timer = null;
    const arm = () => {
      clearTimeout(timer);
      timer = setTimeout(() => finish(null), PICK_TIMEOUT_MS);
    };
    arm();
    const onMouse = () => finish(null);
    document.addEventListener('mousedown', onMouse, true);
    onCleanup(() => {
      clearTimeout(timer);
      document.removeEventListener('mousedown', onMouse, true);
      layer.remove();
    });

    return {
      cancelValue: null,
      onKey(e) {
        if (document.activeElement !== layer) layer.focus({ preventScroll: true });
        const r = pickerKey(e, shown.length, { allowHjkl, extraKeys });
        if (!r) {
          if (!/^(Control|Alt|Shift|Meta)/.test(e.code || '')) arm();
          return true;
        }
        if (r.cancel) finish(null);
        else if (r.index != null) finish({ id: shown[r.index].id });
        else finish(r);
        return true;
      },
    };
  });
}

// ---------------------------------------------------------------- list picker / palette

/**
 * Text input + list. `compute(query) → [{label, hint?, cls?, value}]`. ↑↓ move (wrap), Enter
 * picks, Esc cancels. Resolves `{value, query}` or null. `emptyText`: a string or
 * `(query) → string`. `setup(ctl)` (optional, 「문서 열기」): `ctl = {redraw(), setText(text),
 * setTitle(text, tip), finish(value)}`; it returns `{onInput?(query), onTab?(query),
 * onEnter?(query) → handled?, accept?(value), cleanup?()}` — `accept` replaces "a pick closes the
 * overlay" (it calls `ctl.finish` itself when it is done).
 */
function listOverlay({ title, placeholder = '', initial = '', compute, emptyText = '일치하는 항목이 없습니다', setup = null }) {
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-list-box', () => finish(null));
    onCleanup(() => back.remove());
    const titleEl = title ? h('div', 'ov-title', title) : null;
    if (titleEl) box.appendChild(titleEl);
    const input = h('input', 'ov-input');
    Object.assign(input, { type: 'text', placeholder, value: initial, spellcheck: false, autocomplete: 'off' });
    const list = h('ul', 'ov-list');
    box.append(input, list);
    // keep DOM focus in the input when clicking inside the box
    box.addEventListener('mousedown', (e) => {
      if (e.target !== input) e.preventDefault();
    });

    let items = [];
    let sel = 0;
    let ext = {};
    const pick = (it) => (ext.accept ? ext.accept(it.value) : finish({ value: it.value, query: input.value }));
    const paint = () => {
      [...list.children].forEach((li, i) => li.classList.toggle('sel', i === sel && items.length > 0));
      const cur = items.length ? list.children[sel] : null;
      if (cur && cur.scrollIntoView) cur.scrollIntoView({ block: 'nearest' });
    };
    const draw = () => {
      items = compute(input.value);
      if (sel >= items.length) sel = 0;
      list.replaceChildren();
      if (!items.length) list.appendChild(h('li', 'ov-empty', typeof emptyText === 'function' ? emptyText(input.value) : emptyText));
      items.forEach((it, i) => {
        const li = h('li', `ov-item ${it.cls || ''}`);
        li.appendChild(h('span', 'ov-label', it.label));
        if (it.hint) li.appendChild(h('span', 'ov-hint', it.hint));
        li.addEventListener('mousedown', (e) => {
          e.preventDefault();
          sel = i;
          pick(it);
        });
        list.appendChild(li);
      });
      paint();
    };
    input.addEventListener('input', () => {
      sel = 0;
      if (ext.onInput) ext.onInput(input.value);
      draw();
    });
    if (setup) {
      ext =
        setup({
          redraw: draw,
          setText(text) {
            input.value = text;
            input.setSelectionRange(text.length, text.length);
            sel = 0;
            draw();
          },
          setTitle(text, tip = '') {
            if (!titleEl) return;
            titleEl.textContent = text;
            titleEl.title = tip;
          },
          finish: (value) => finish({ value, query: input.value }),
        }) || {};
      if (ext.cleanup) onCleanup(ext.cleanup);
    }
    draw();
    input.focus();
    input.select();

    return {
      cancelValue: null,
      onKey(e) {
        if (composing(e)) return false; // the IME owns Enter/arrows while composing Hangul
        if (e.code === 'Escape') {
          finish(null);
          return true;
        }
        if (e.target !== input) {
          input.focus();
          return true;
        }
        if (e.code === 'ArrowDown' || e.code === 'ArrowUp') {
          sel = listMove(sel, items.length, e.code === 'ArrowDown' ? 1 : -1);
          paint();
          return true;
        }
        if (isEnter(e)) {
          if (e.repeat || (ext.onEnter && ext.onEnter(input.value))) return true;
          if (items.length) pick(items[sel]);
          return true;
        }
        if (e.code === 'Tab') {
          if (ext.onTab) ext.onTab(input.value);
          return true;
        }
        return false; // typing, Backspace, Ctrl+V … go to the input
      },
    };
  });
}

/**
 * Command palette: input + fuzzy list over `entries` ({label, hint?, keys?, run}; `keys` = hidden
 * search words, matched but not shown). Enter closes the palette, then runs the entry.
 */
export async function palette(entries) {
  const labels = entries.map(paletteSearchText);
  const r = await listOverlay({
    title: '커맨드 팔레트',
    placeholder: '명령, 탭, 창, 그룹 이름 검색',
    compute: (q) => fuzzyRank(labels, q).map((i) => ({ label: entries[i].label, hint: entries[i].hint, value: entries[i] })),
  });
  if (!r || !r.value) return;
  try {
    await r.value.run();
  } catch (err) {
    toast(err);
  }
}

/** 「문서 열기」: wait after the last keystroke before asking `complete` about a typed path. */
const DOC_COMPLETE_DELAY_MS = 120;

/**
 * 「문서 열기」 (plan 261204 ③): opens at once with 「목록을 읽는 중…」 until `load()` (doc_list)
 * answers — open docs, recent, the tab folder, then workspaceRoot; a cut list says so in the
 * title. A typed / pasted path is asked of `complete(text)` (doc_complete, debounced): it adds
 * 「열기: rel」 and the folder's names; Tab completes the folder part. Resolves the path to open
 * (root-relative or absolute) or null.
 */
export async function pickDoc({ load, complete }) {
  let list = null; // doc_list answer
  let failed = null; // why it could not be read
  let path = null; // {asked, open, names, tabbed}: the last doc_complete answer
  let pending = false; // a doc_complete for the text in the box is on its way
  let seq = 0; // answers to older texts are dropped
  let timer = null;
  const r = await listOverlay({
    title: '문서 열기',
    placeholder: 'md·txt 검색 · 경로 붙여넣기 · Tab 폴더 완성',
    compute: (q) => docPickerRows(list, q, path),
    emptyText: (q) => docEmptyText({ list, failed, query: q, pathPending: pending }),
    setup(ctl) {
      let alive = true;
      /** Ask about `text`; `tabbed`: list the names even when the text does not look like a path,
       * and take the completed text into the box (once, then list that folder). */
      const ask = (text, tabbed, takeCompletion = false) => {
        clearTimeout(timer);
        const my = ++seq;
        const asked = pathText(text);
        pending = true;
        ctl.redraw();
        complete(text).then(
          (res) => {
            if (!alive || my !== seq) return;
            pending = false;
            if (takeCompletion && res.text && res.text !== asked && res.text.length > asked.length) {
              ctl.setText(res.text);
              ask(res.text, true);
              return;
            }
            path = { asked, open: res.open || null, names: res.names || [], tabbed };
            ctl.redraw();
          },
          (err) => {
            if (!alive || my !== seq) return;
            pending = false;
            path = { asked, open: null, names: [], tabbed };
            console.warn('[agentboard] doc_complete', err);
            ctl.redraw();
          },
        );
      };
      Promise.resolve()
        .then(load)
        .then(
          (l) => {
            if (!alive) return;
            list = l;
            const t = docPickerTitle(l);
            ctl.setTitle(t.text, t.tip);
            ctl.redraw();
          },
          (err) => {
            if (!alive) return;
            failed = String((err && err.message) || err);
            ctl.redraw();
          },
        );
      return {
        onInput(q) {
          clearTimeout(timer);
          seq++; // an answer for the old text is stale
          pending = looksLikePath(q);
          if (pending) timer = setTimeout(() => ask(q, false), DOC_COMPLETE_DELAY_MS);
        },
        onTab(q) {
          ask(q, true, true);
        },
        // A path pasted and Enter at once (its answer not in yet): open what it names, not the
        // first fuzzy row.
        onEnter(q) {
          if (!pending || !looksLikePath(q)) return false;
          clearTimeout(timer);
          const my = ++seq;
          complete(q).then(
            (res) => {
              if (!alive || my !== seq) return; // typed on since: that Enter is stale
              if (res.open) ctl.finish(res.open.path);
              else {
                pending = false;
                path = { asked: pathText(q), open: null, names: res.names || [], tabbed: false };
                ctl.redraw();
              }
            },
            () => {
              if (alive && my === seq) {
                pending = false;
                ctl.redraw();
              }
            },
          );
          return true;
        },
        accept(value) {
          if (value.open) ctl.finish(value.open);
          else if (value.complete) {
            ctl.setText(value.complete);
            ask(value.complete, true);
          } else if (value.file) {
            complete(value.file).then(
              (res) => {
                if (!alive) return;
                if (res.open) ctl.finish(res.open.path);
                else {
                  ctl.setText(value.file);
                  ask(value.file, true);
                }
              },
              () => {},
            );
          }
        },
        cleanup() {
          alive = false;
          clearTimeout(timer);
        },
      };
    },
  });
  return r ? r.value : null;
}

/** Single-line text input. Enter → the text, Esc → null. */
export function prompt(title, initial = '') {
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-prompt', () => finish(null));
    onCleanup(() => back.remove());
    box.appendChild(h('div', 'ov-title', title));
    const input = h('input', 'ov-input');
    Object.assign(input, { type: 'text', value: initial, spellcheck: false, autocomplete: 'off' });
    box.appendChild(input);
    input.focus();
    input.select();
    return {
      cancelValue: null,
      onKey(e) {
        if (composing(e)) return false;
        if (e.code === 'Escape') {
          finish(null);
          return true;
        }
        if (e.target !== input) {
          input.focus();
          return true;
        }
        if (isEnter(e)) {
          if (!e.repeat) finish(input.value);
          return true;
        }
        if (e.code === 'Tab') return true;
        return false;
      },
    };
  });
}

/**
 * Multi-line text input (inbox 할일로, file paths). Enter adds a line, Ctrl+Enter submits
 * (→ the text), Esc cancels (→ null). Every other key types into the box: no app shortcut and no
 * applet key fires underneath while it is open.
 */
export function promptText(title, { initial = '', placeholder = '', hint = 'Ctrl+Enter: 확인 · Esc: 취소' } = {}) {
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-prompt ov-prompt-multi', () => finish(null));
    onCleanup(() => back.remove());
    box.appendChild(h('div', 'ov-title', title));
    const input = h('textarea', 'ov-input ov-textarea');
    Object.assign(input, { value: initial, placeholder, spellcheck: false, rows: 6 });
    box.appendChild(input);
    if (hint) box.appendChild(h('div', 'ov-hint-line', hint));
    input.focus();
    return {
      cancelValue: null,
      onKey(e) {
        if (composing(e)) return false;
        if (e.code === 'Escape') {
          finish(null);
          return true;
        }
        if (e.target !== input) {
          input.focus();
          return true;
        }
        if (isEnter(e) && e.ctrlKey) {
          if (!e.repeat) finish(input.value);
          return true;
        }
        if (e.code === 'Tab') return true;
        return false;
      },
    };
  });
}

/** Pick one of `options` ({label, hint?, value}) with ↑↓ / typing + Enter; null on Esc. */
export async function choose(title, options) {
  const labels = options.map((o) => o.label);
  const r = await listOverlay({
    title,
    compute: (q) => fuzzyRank(labels, q).map((i) => ({ label: options[i].label, hint: options[i].hint, value: options[i].value })),
  });
  return r ? r.value : null;
}

// ---------------------------------------------------------------- dialogs

/** Y / Enter = yes (true), N / Esc = no (false). Closing it any other way → false. */
/** Y/N dialog → bool. `enterYes: false` makes Enter do nothing (only Y confirms). */
export function confirm(message, opts = {}) {
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-confirm', () => finish(false));
    onCleanup(() => back.remove());
    box.appendChild(h('div', 'ov-message', message));
    const btns = h('div', 'ov-buttons');
    const yes = h('button', 'ov-btn primary', '예 (Y)');
    const no = h('button', 'ov-btn', '아니오 (N)');
    yes.addEventListener('mousedown', (e) => (e.preventDefault(), finish(true)));
    no.addEventListener('mousedown', (e) => (e.preventDefault(), finish(false)));
    btns.append(yes, no);
    box.appendChild(btns);
    box.focus();
    return {
      cancelValue: false,
      onKey(e) {
        if (document.activeElement !== box) box.focus();
        const answer = confirmKey(e, opts); // null for auto-repeat: a held Enter must not answer
        if (answer !== null) finish(answer);
        return true;
      },
    };
  });
}

/** Error lines (`파일:줄:열 — 원인`) in a panel; Esc / Enter closes. Text is selectable. */
export function showErrors(lines) {
  const list = Array.isArray(lines) ? lines : [];
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-errors', () => finish(null));
    onCleanup(() => back.remove());
    box.appendChild(h('div', 'ov-title', list.length ? `설정 오류 ${list.length}개 — Esc: 닫기` : '설정 오류 — Esc: 닫기'));
    const ul = h('ul', 'ov-error-list');
    if (!list.length) ul.appendChild(h('li', 'ov-empty', '설정 오류가 없습니다'));
    for (const l of list) ul.appendChild(h('li', 'ov-error', l));
    box.appendChild(ul);
    box.focus();
    return {
      cancelValue: null,
      onKey(e) {
        if (e.code === 'Escape' || isEnter(e)) {
          finish(null);
          return true;
        }
        if (e.ctrlKey && (e.code === 'KeyC' || e.code === 'KeyA')) return false; // copy the text
        const step = { ArrowDown: 40, ArrowUp: -40, PageDown: ul.clientHeight, PageUp: -ul.clientHeight }[e.code];
        if (step) ul.scrollBy(0, step);
        return true;
      },
    };
  });
}

// ---------------------------------------------------------------- 원격 접속 정보 (this PC only)

const TOKEN_MASK = '••••••••••••••••';

/**
 * 「원격 접속 정보」 (remote spec §9.3): `lines` (remoteInfoLines — never the token) and the token,
 * masked. The token enters the DOM only after 보기 (`reveal() → Promise<token>`); 복사 copies it
 * without showing it (`copy(token)`). With 보기 the `.ov-qr` slot gets the phone-login QR
 * (`qr(token) → Promise<svg markup | null>`, null = no Tailscale address → a note instead).
 * Hiding or closing wipes the token text and the QR. Esc / Enter closes; V = 보기/가리기, C = 복사.
 */
export function remoteInfo(lines, { reveal, copy, qr = async () => null }) {
  return open((finish, onCleanup) => {
    const { back, box } = dialog('ov-errors ov-remote', () => finish(null));
    box.appendChild(h('div', 'ov-title', '원격 접속 정보 — Esc: 닫기'));
    const ul = h('ul', 'ov-error-list');
    for (const l of lines) ul.appendChild(h('li', 'ov-remote-line', l));
    box.appendChild(ul);
    const row = h('div', 'ov-token');
    const value = h('span', 'ov-token-value', TOKEN_MASK);
    const show = h('button', 'ov-btn', '보기 (V)');
    const copyBtn = h('button', 'ov-btn', '복사 (C)');
    row.append(h('span', 'ov-token-label', '토큰:'), value, show, copyBtn);
    box.appendChild(row);
    const qrSlot = h('div', 'ov-qr'); // phone-login QR slot: filled after 보기, emptied by hide()
    box.appendChild(qrSlot);
    let shown = false;
    let busy = false;
    let closed = false;
    const hide = () => {
      shown = false;
      value.textContent = TOKEN_MASK;
      show.textContent = '보기 (V)';
      qrSlot.replaceChildren();
    };
    const fillQr = async (token) => {
      let svg = null;
      let note = 'Tailscale 주소(tsHost)가 없어 QR 을 만들 수 없습니다';
      try {
        svg = await qr(token);
      } catch (err) {
        note = `QR 을 만들 수 없습니다: ${err}`;
      }
      if (closed || !shown) return; // hidden or closed meanwhile: nothing to show
      if (svg) {
        const img = h('div', 'ov-qr-img');
        img.innerHTML = svg; // qr.js builds the markup from the module matrix only (no text)
        qrSlot.replaceChildren(img, h('div', 'ov-qr-note', '폰 카메라로 찍으면 바로 로그인됩니다(Tailscale 로그인된 폰)'));
      } else {
        qrSlot.replaceChildren(h('div', 'ov-qr-note', note));
      }
    };
    onCleanup(() => {
      closed = true;
      hide();
      back.remove();
    });
    const toggle = async () => {
      if (shown) return hide();
      if (busy) return undefined;
      busy = true;
      try {
        const token = await reveal();
        if (closed) return undefined;
        value.textContent = token;
        show.textContent = '가리기 (V)';
        shown = true;
        await fillQr(token);
      } catch (err) {
        if (!closed) toast(err);
      } finally {
        busy = false;
      }
      return undefined;
    };
    const doCopy = async () => {
      try {
        await copy(await reveal());
        toast('토큰을 복사했습니다', 'info');
      } catch (err) {
        toast(err);
      }
    };
    show.addEventListener('mousedown', (e) => (e.preventDefault(), toggle()));
    copyBtn.addEventListener('mousedown', (e) => (e.preventDefault(), doCopy()));
    box.focus();
    return {
      cancelValue: null,
      onKey(e) {
        if (e.code === 'Escape' || isEnter(e)) {
          finish(null);
          return true;
        }
        if (e.ctrlKey && (e.code === 'KeyC' || e.code === 'KeyA')) return false; // copy the text
        const plain = !e.ctrlKey && !e.altKey && !e.metaKey && !e.repeat;
        if (plain && e.code === 'KeyV') toggle();
        else if (plain && e.code === 'KeyC') doCopy();
        return true;
      },
    };
  });
}

/** Message above the status bar for TOAST_MS (newest at the bottom, at most 4). `kind: 'info'`
 * marks a success notice (errors are the default). */
export function toast(message, kind = '') {
  const text = message && message.message ? message.message : String(message);
  let box = document.getElementById('toasts');
  if (!box) {
    box = h('div');
    box.id = 'toasts';
    document.body.appendChild(box);
  }
  const t = h('div', kind === 'info' ? 'toast info' : 'toast', text);
  box.appendChild(t);
  while (box.children.length > 4) box.firstChild.remove();
  setTimeout(() => t.remove(), TOAST_MS);
}

// ---------------------------------------------------------------- new-tab wizard

/** ① workspace dir (fuzzy; unknown name → create) → ② role (일반 / Manager) → ③ template →
 * CreateTab (Manager: config-persisting backend path, no template step). Esc cancels. */
export function newTabWizard() {
  return newTabFlow({
    alive: flowGuard(),
    listDirs: () => api.listDirs(),
    listTemplates: () => api.listTemplates(),
    defaultTemplate: () => api.defaultTemplate(),
    pickDir: (dirs) =>
      listOverlay({
        title: '새 탭 ① 작업 폴더 — 목록에 없는 이름을 입력하면 새로 만듭니다',
        placeholder: '폴더 이름',
        emptyText: '폴더가 없습니다. 새 이름을 입력하세요',
        compute: (q) =>
          dirChoices(dirs, q).map((c) => ({
            label: c.create ? `새 폴더 만들기: ${c.dir}` : c.dir,
            cls: c.create ? 'create' : '',
            value: c,
          })),
      }).then((r) => (r ? r.value : null)),
    confirm,
    createDir: (name) => api.createDir(name),
    pickRole: (dir) =>
      choose(`새 탭 ② 역할 — 폴더: ${dir}`, [
        { label: '일반', hint: '템플릿을 골라 에이전트 탭을 엽니다', value: 'plain' },
        { label: 'Manager', hint: '상시업무 Manager 탭 — config.json에 기록되어 재시작 후에도 유지', value: 'manager' },
      ]),
    createManager: (req) => cfg.createManager(req),
    pickTemplate: (list, def, dir) =>
      listOverlay({
        title: `새 탭 ③ 템플릿 — 폴더: ${dir}`,
        placeholder: '템플릿 이름',
        emptyText: '템플릿이 없습니다',
        compute: (q) => fuzzyRank(list, q).map((i) => ({ label: list[i], hint: list[i] === def ? '기본값' : '', value: list[i] })),
      }).then((r) => (r ? r.value : null)),
    createTab: (cmd) => cfg.createTab(cmd),
    toast,
  });
}

/** Remote 「자료 저장」 (spec §10.3): the browser's file picker (multiple); resolves [] on cancel. */
export function pickFiles() {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = true;
    input.style.display = 'none';
    input.addEventListener('change', () => {
      resolve([...(input.files || [])]);
      input.remove();
    });
    input.addEventListener('cancel', () => {
      resolve([]);
      input.remove();
    });
    document.body.appendChild(input);
    input.click();
  });
}
