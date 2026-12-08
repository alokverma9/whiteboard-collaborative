const DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE = DIGITS.length; // 62
const ZERO_CHAR = "0";
const DEFAULT_INITIAL_KEY = "a0";

function charIndex(ch: string): number {
  const idx = DIGITS.indexOf(ch);
  if (idx === -1) {
    throw new Error(`Invalid fractional index character: ${ch}`);
  }
  return idx;
}

function midpoint(a: string, b: string | null): string {
  if (b !== null && a >= b) {
    throw new Error(`Invalid fractional index ordering: "${a}" >= "${b}"`);
  }

  if (a === "" && b === null) {
    return DEFAULT_INITIAL_KEY;
  }

  // Find longest common prefix where a and b match (padding a with '0' if shorter).
  if (b !== null) {
    let n = 0;
    while (n < b.length) {
      const ca = n < a.length ? (a[n] ?? ZERO_CHAR) : ZERO_CHAR;
      const cb = b[n] ?? ZERO_CHAR;
      if (ca !== cb) {
        break;
      }
      n += 1;
    }
    if (n > 0) {
      return b.slice(0, n) + midpoint(a.slice(n), b.slice(n));
    }
  }

  const digitA = a.length > 0 ? charIndex(a[0] ?? ZERO_CHAR) : 0;
  const digitB = b !== null && b.length > 0 ? charIndex(b[0] ?? ZERO_CHAR) : BASE;

  if (digitB - digitA > 1) {
    const midDigit = Math.round((digitA + digitB) * 0.5);
    return DIGITS[midDigit] ?? "V";
  }

  // Adjacent digits (or digitA === digitB with b longer): keep prefix from a and
  // bisect strictly after `a.slice(1)` up to `null` (which is < b since b[0] > a[0]).
  if (b !== null && b.length > 1 && digitA === digitB) {
    // Only happens if a was shorter than b and padded with '0' at position 0, which
    // means a === "" so digitA === 0 === digitB.
    return ZERO_CHAR + midpoint(a.slice(1), b.slice(1));
  }

  const head = a.length > 0 ? (a[0] ?? ZERO_CHAR) : ZERO_CHAR;
  return head + midpoint(a.slice(1), null);
}

/**
 * Validate a fractional index string (`1..128` base-62 chars, no trailing '0' ambiguity
 * issues for generated keys).
 */
export function isValidFractionalIndex(key: string): boolean {
  if (key.length === 0 || key.length > 128 || /^0+$/.test(key)) {
    return false;
  }
  for (let i = 0; i < key.length; i += 1) {
    const ch = key[i];
    if (ch === undefined || !DIGITS.includes(ch)) {
      return false;
    }
  }
  return true;
}

/**
 * Generate a fractional index string strictly between `a` and `b` using ASCII
 * codepoint order (`a < result < b`). Pass `null` for an unbounded side.
 */
export function generateKeyBetween(a: string | null, b: string | null): string {
  if (a === null && b === null) {
    return DEFAULT_INITIAL_KEY;
  }
  if (a !== null && !isValidFractionalIndex(a)) {
    throw new Error(`Invalid lower fractional index: ${a}`);
  }
  if (b !== null && !isValidFractionalIndex(b)) {
    throw new Error(`Invalid upper fractional index: ${b}`);
  }
  if (a !== null && b !== null && a >= b) {
    throw new Error(`Lower bound "${a}" must be < upper bound "${b}"`);
  }

  if (a === null && b !== null) {
    // Find a key strictly < b. Note: a key consisting purely of '0's cannot be
    // decremented further without extending with a smaller prefix, so avoid trailing '0'
    // on generated keys and prepend '0' if b starts with '0'.
    let key = midpoint("", b);
    while (key.endsWith(ZERO_CHAR)) {
      key = midpoint(key, b);
    }
    return key;
  }

  if (a !== null && b === null) {
    // Increment above `a` cleanly without drifting long on repeated appends.
    const first = a[0] ?? "a";
    const idx = charIndex(first);
    if (idx < BASE - 1) {
      // If single char or appending after normal keys, try stepping first char or second.
      if (a.length <= 2) {
        const lastIdx = charIndex(a[a.length - 1] ?? ZERO_CHAR);
        if (lastIdx < BASE - 1) {
          const candidate = a.slice(0, -1) + (DIGITS[lastIdx + 1] ?? "z");
          if (candidate > a) {
            return candidate;
          }
        }
      }
      return DIGITS[idx + 1] ?? "z";
    }
    return midpoint(a, null);
  }

  // Both bounds non-null: ensure generated key never ends with '0' unless forced,
  // keeping future bisections simple.
  return midpoint(a ?? "", b);
}

/** Generate `n` strictly increasing keys between `a` and `b`. */
export function generateNKeysBetween(a: string | null, b: string | null, n: number): string[] {
  if (n <= 0) {
    return [];
  }
  if (n === 1) {
    return [generateKeyBetween(a, b)];
  }
  const mid = Math.floor(n / 2);
  const pivot = generateKeyBetween(a, b);
  const left = generateNKeysBetween(a, pivot, mid);
  const right = generateNKeysBetween(pivot, b, n - mid - 1);
  return [...left, pivot, ...right];
}

/** Compare two z-order strings using exact ASCII/UTF-16 codepoint order. */
export function compareZIndex(a: string, b: string): number {
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}

/** Return a sorted copy of objects ordered back-to-front by `(z, id)`. */
export function sortByZOrder<T extends { readonly z: string; readonly id: string }>(
  items: readonly T[],
): T[] {
  return [...items].sort((left, right) => {
    const cmp = compareZIndex(left.z, right.z);
    if (cmp !== 0) return cmp;
    if (left.id < right.id) return -1;
    if (left.id > right.id) return 1;
    return 0;
  });
}
