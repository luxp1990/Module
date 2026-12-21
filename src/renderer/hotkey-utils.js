// hotkey-utils.js: Pure physical-key (e.code) mapping, blacklist check, and display formatting.
// Works both in browser (window.HotkeyUtils) and Node.js (module.exports) for unit testing.
(function (root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.HotkeyUtils = api;
  }
})(typeof window !== 'undefined' ? window : globalThis, function () {
  'use strict';

  const MODIFIER_CODES = {
    ControlLeft: true,
    ControlRight: true,
    ShiftLeft: true,
    ShiftRight: true,
    AltLeft: true,
    AltRight: true,
    MetaLeft: true,
    MetaRight: true,
    OSLeft: true,
    OSRight: true,
  };

  // Canonical key names accepted by global-hotkey 0.8.0 (Shortcut::from_str).
  const CODE_TO_CANONICAL = {
    Backquote: 'Backquote',
    Minus: 'Minus',
    Equal: 'Equal',
    BracketLeft: 'BracketLeft',
    BracketRight: 'BracketRight',
    Backslash: 'Backslash',
    Semicolon: 'Semicolon',
    Quote: 'Quote',
    Comma: 'Comma',
    Period: 'Period',
    Slash: 'Slash',
    Space: 'Space',
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    Insert: 'Insert',
    Home: 'Home',
    End: 'End',
    PageUp: 'PageUp',
    PageDown: 'PageDown',
    ArrowUp: 'ArrowUp',
    ArrowDown: 'ArrowDown',
    ArrowLeft: 'ArrowLeft',
    ArrowRight: 'ArrowRight',
    NumpadAdd: 'NumpadAdd',
    NumpadSubtract: 'NumpadSubtract',
    NumpadMultiply: 'NumpadMultiply',
    NumpadDivide: 'NumpadDivide',
    NumpadDecimal: 'NumpadDecimal',
    NumpadEnter: 'NumpadEnter',
    NumpadEqual: 'NumpadEqual',
  };

  for (let i = 0; i < 26; i++) {
    const ch = String.fromCharCode(65 + i);
    CODE_TO_CANONICAL[`Key${ch}`] = `Key${ch}`;
  }
  for (let i = 0; i <= 9; i++) {
    CODE_TO_CANONICAL[`Digit${i}`] = `Digit${i}`;
    CODE_TO_CANONICAL[`Numpad${i}`] = `Numpad${i}`;
  }
  for (let i = 1; i <= 24; i++) {
    CODE_TO_CANONICAL[`F${i}`] = `F${i}`;
  }

  // Fallback mapping when event.code is unavailable (e.g. synthetic keyboard events).
  const FALLBACK_KEY_TO_CANONICAL = {
    '`': 'Backquote',
    '~': 'Backquote',
    '-': 'Minus',
    '_': 'Minus',
    '=': 'Equal',
    '+': 'Equal',
    '[': 'BracketLeft',
    '{': 'BracketLeft',
    ']': 'BracketRight',
    '}': 'BracketRight',
    '\\': 'Backslash',
    '|': 'Backslash',
    ';': 'Semicolon',
    ':': 'Semicolon',
    "'": 'Quote',
    '"': 'Quote',
    ',': 'Comma',
    '<': 'Comma',
    '.': 'Period',
    '>': 'Period',
    '/': 'Slash',
    '?': 'Slash',
    '!': 'Digit1',
    '@': 'Digit2',
    '#': 'Digit3',
    '$': 'Digit4',
    '%': 'Digit5',
    '^': 'Digit6',
    '&': 'Digit7',
    '*': 'Digit8',
    '(': 'Digit9',
    ')': 'Digit0',
    ' ': 'Space',
    Spacebar: 'Space',
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    Insert: 'Insert',
    Home: 'Home',
    End: 'End',
    PageUp: 'PageUp',
    PageDown: 'PageDown',
    ArrowUp: 'ArrowUp',
    ArrowDown: 'ArrowDown',
    ArrowLeft: 'ArrowLeft',
    ArrowRight: 'ArrowRight',
  };

  // Friendly labels for UI display (never leak raw DOM codes like BracketLeft or Digit1).
  const DISPLAY_KEY_MAP = {
    CommandOrControl: 'Ctrl',
    CmdOrCtrl: 'Ctrl',
    Control: 'Ctrl',
    Ctrl: 'Ctrl',
    Shift: 'Shift',
    Alt: 'Alt',
    Option: 'Alt',
    Super: 'Win',
    Meta: 'Win',
    Command: 'Cmd',
    Cmd: 'Cmd',
    Backquote: '`',
    Minus: '-',
    Equal: '=',
    BracketLeft: '[',
    BracketRight: ']',
    Backslash: '\\',
    Semicolon: ';',
    Quote: "'",
    Comma: ',',
    Period: '.',
    Slash: '/',
    Space: 'Space',
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    Insert: 'Insert',
    Home: 'Home',
    End: 'End',
    PageUp: 'PageUp',
    PageDown: 'PageDown',
    ArrowUp: 'Up',
    ArrowDown: 'Down',
    ArrowLeft: 'Left',
    ArrowRight: 'Right',
    NumpadAdd: 'Num+',
    NumpadSubtract: 'Num-',
    NumpadMultiply: 'Num*',
    NumpadDivide: 'Num/',
    NumpadDecimal: 'Num.',
    NumpadEnter: 'NumEnter',
    NumpadEqual: 'Num=',
  };

  // Forbid Ctrl + single letter to avoid hijacking common system/editor shortcuts.
  const HOTKEY_BLACKLIST = {
    C: true, V: true, X: true, A: true, Z: true,
    S: true, P: true, F: true, D: true, W: true,
    N: true, B: true, G: true, H: true, R: true,
    Q: true, U: true, E: true, O: true, Y: true,
    L: true, K: true, J: true, I: true, M: true,
    T: true, COMMANDORCONTROL: true,
  };

  function toDisplayToken(token) {
    if (!token) return '';
    if (DISPLAY_KEY_MAP[token]) return DISPLAY_KEY_MAP[token];
    const keyMatch = /^Key([A-Z])$/i.exec(token);
    if (keyMatch) return keyMatch[1].toUpperCase();
    const digitMatch = /^Digit([0-9])$/i.exec(token);
    if (digitMatch) return digitMatch[1];
    const numpadMatch = /^Numpad([0-9])$/i.exec(token);
    if (numpadMatch) return `Num${numpadMatch[1]}`;
    return token;
  }

  function resolveCanonicalMainKey(event) {
    if (!event) return '';
    const code = typeof event.code === 'string' ? event.code : '';
    if (code && MODIFIER_CODES[code]) return '';
    if (code && CODE_TO_CANONICAL[code]) {
      return CODE_TO_CANONICAL[code];
    }

    const key = typeof event.key === 'string' ? event.key : '';
    if (!key || key === 'Control' || key === 'Shift' || key === 'Alt' || key === 'Meta' || key === 'OS') {
      return '';
    }
    if (FALLBACK_KEY_TO_CANONICAL[key]) {
      return FALLBACK_KEY_TO_CANONICAL[key];
    }
    if (/^[a-zA-Z]$/.test(key)) {
      return `Key${key.toUpperCase()}`;
    }
    if (/^[0-9]$/.test(key)) {
      return `Digit${key}`;
    }
    if (/^F([1-9]|1[0-9]|2[0-4])$/i.test(key)) {
      return key.toUpperCase();
    }
    return '';
  }

  function eventToCanonicalKey(event) {
    if (!event) return { action: 'ignore' };
    if (event.code === 'Escape' || event.key === 'Escape') {
      return { action: 'cancel' };
    }
    if (event.repeat) {
      return { action: 'ignore' };
    }

    const parts = [];
    if (event.ctrlKey || event.metaKey) parts.push('CommandOrControl');
    if (event.shiftKey) parts.push('Shift');
    if (event.altKey) parts.push('Alt');

    const mainKey = resolveCanonicalMainKey(event);
    if (parts.length === 0 || !mainKey) {
      return { action: 'invalid' };
    }

    const displayKey = toDisplayToken(mainKey);
    const hasCtrlOnly = parts.length === 1 && parts[0] === 'CommandOrControl';
    if (hasCtrlOnly && HOTKEY_BLACKLIST[displayKey.toUpperCase()]) {
      return { action: 'forbidden', key: displayKey };
    }

    parts.push(mainKey);
    const canonical = parts.join('+');
    return {
      action: 'capture',
      canonical,
      display: formatHotkeyDisplay(canonical),
    };
  }

  function formatHotkeyDisplay(raw) {
    if (typeof raw !== 'string' || !raw.trim()) return '';
    return raw
      .split('+')
      .map((part) => toDisplayToken(part.trim()))
      .filter(Boolean)
      .join(' + ');
  }

  return {
    MODIFIER_CODES,
    CODE_TO_CANONICAL,
    DISPLAY_KEY_MAP,
    HOTKEY_BLACKLIST,
    toDisplayToken,
    resolveCanonicalMainKey,
    eventToCanonicalKey,
    formatHotkeyDisplay,
  };
});
