export type HotkeyScope = "global" | "composing" | "idle_cn";

/**
 * Canonicalize & validate hotkey spec strings using the EXACT modifier, F-key, punctuation,
 * OS-reserved combo (`Alt+Tab`, `Alt+F4`), and `HotkeyScope` rules of Rust `ParsedHotkey::parse_scoped`
 * (`core/xingyu-core/src/settings.rs`). Returns `null` for disabled, invalid, or out-of-scope specs.
 */
export function canonicalizeHotkeySpec(
  raw: string | undefined | null,
  scope: HotkeyScope = "global"
): string | null {
  const trimmed = (raw ?? "").trim();
  const lowFull = trimmed.toLowerCase();
  if (!trimmed || lowFull === "none" || lowFull === "off" || lowFull === "disabled") {
    return null;
  }

  let work = trimmed;
  let trailingPlus = false;
  if (work === "+") {
    trailingPlus = true;
    work = "";
  } else if (work.endsWith("++")) {
    trailingPlus = true;
    work = work.slice(0, -2);
  }

  const tokens: string[] = [];
  if (work.length > 0) {
    for (const part of work.split("+")) {
      const p = part.trim();
      if (!p) return null;
      tokens.push(p);
    }
  }
  if (trailingPlus) tokens.push("+");
  if (tokens.length === 0) return null;

  let hasCtrl = false;
  let hasAlt = false;
  let hasShift = false;
  let keyTok: string | null = null;

  for (const tok of tokens) {
    const low = tok.toLowerCase();
    if (low === "ctrl" || low === "control" || tok === "⌃") {
      hasCtrl = true;
    } else if (low === "shift" || tok === "⇧") {
      hasShift = true;
    } else if (low === "alt" || low === "option" || low === "opt" || tok === "⌥") {
      hasAlt = true;
    } else if (low === "cmd" || low === "command" || low === "meta" || low === "win" || low === "super" || tok === "⌘") {
      return null;
    } else {
      if (keyTok !== null) return null;
      keyTok = low;
    }
  }
  if (!keyTok) return null;

  const keyAliasMap: Record<string, string> = {
    tab: "tab",
    space: "space",
    "'": "'",
    '"': "'",
    quote: "'",
    apostrophe: "'",
    ";": ";",
    ":": ";",
    semicolon: ";",
    ",": ",",
    "<": ",",
    comma: ",",
    ".": ".",
    ">": ".",
    period: ".",
    "/": "/",
    "?": "/",
    slash: "/",
    "-": "-",
    _: "-",
    minus: "-",
    "=": "=",
    "+": "=",
    equal: "=",
    plus: "=",
    "[": "[",
    "{": "[",
    bracketleft: "[",
    "]": "]",
    "}": "]",
    bracketright: "]",
    "\\": "\\",
    "|": "\\",
    backslash: "\\",
    "`": "`",
    "~": "`",
    backquote: "`",
    grave: "`",
  };

  let canonKey: string | null = keyAliasMap[keyTok] ?? null;
  let isFn = false;
  let isAlpha = false;
  if (canonKey === null) {
    if (keyTok.startsWith("f") && keyTok.length >= 2 && keyTok.length <= 3 && /^\d+$/.test(keyTok.slice(1))) {
      const fn = Number.parseInt(keyTok.slice(1), 10);
      if (fn >= 1 && fn <= 12) {
        canonKey = `f${fn}`;
        isFn = true;
      }
    } else if (keyTok.length === 1 && /^[a-z0-9]$/.test(keyTok)) {
      canonKey = keyTok;
      isAlpha = /^[a-z]$/.test(keyTok);
    }
  }
  if (canonKey === null) return null;

  // R504: Block OS-reserved system combos (`Alt+Tab`, `Alt+F4`) & enforce exact Rust HotkeyScope!
  if (hasAlt && !hasCtrl && !hasShift && (canonKey === "tab" || canonKey === "f4")) {
    return null;
  }
  const hasCA = hasCtrl || hasAlt;
  const allowed =
    scope === "global"
      ? hasCA || isFn
      : scope === "composing"
      ? hasCA || isFn || canonKey === "tab"
      : hasCA || isFn || (hasShift && !hasCtrl && !hasAlt && isAlpha);
  if (!allowed) return null;

  const out: string[] = [];
  if (hasCtrl) out.push("ctrl");
  if (hasAlt) out.push("alt");
  if (hasShift) out.push("shift");
  out.push(canonKey);
  return out.join("+");
}
