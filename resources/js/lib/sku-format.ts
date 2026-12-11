/**
 * Prefix patterns for SKUs and document numbers (Sprint 13), as the server reads them: a preview
 * of the next number and the same rules as `numbering::check_prefix_pattern`, for instant
 * feedback. The server checks again on save.
 */

/** The longest pattern, placeholders included (`numbering::PREFIX_PATTERN_MAX_CHARS`). */
export const PREFIX_PATTERN_MAX_CHARS = 20;

/** The digits a number may be padded to (`numbering::PADDING_DIGITS`). */
export const PADDING_DIGITS = { min: 1, max: 10 } as const;

/** The highest next number the server accepts (`numbering::NEXT_NUMBER_MAX`). */
export const NEXT_NUMBER_MAX = 999_999_999;

/** The placeholders a pattern may hold, filled in with the company's local date. */
export const PREFIX_PLACEHOLDERS = ['{year}', '{yy}', '{month}'] as const;

const SEPARATORS = ['-', '/', '.', '_'];

/** A company's local date as the server sends it (`2026-03-05`). */
function parts(today: string): { year: number; month: number } {
    const [year, month] = today.split('-').map(Number);
    return { year, month };
}

/** The pattern filled in for `today` (`2026-03-05`): `ALPHA-{year}-` gives `ALPHA-2026-`, `{yy}` `26`, `{month}` `03`. */
export function fillPrefix(pattern: string, today: string): string {
    const { year, month } = parts(today);
    return pattern
        .replaceAll('{year}', String(year).padStart(4, '0'))
        .replaceAll('{yy}', String(((year % 100) + 100) % 100).padStart(2, '0'))
        .replaceAll('{month}', String(month).padStart(2, '0'));
}

/** A filled-in prefix, then the number padded to `digits` (more once it outgrows them): `P26` + 42 + 5 → `P2600042`. */
export function formatNumber(prefix: string, number: number, digits: number): string {
    return prefix + String(number).padStart(Math.max(digits, 0), '0');
}

/** The pattern filled in for `today`, then the padded number: `P{yy}`, 42, 5 digits → `P2600042`. */
export function previewNumber(pattern: string, today: string, number: number, digits: number): string {
    return formatNumber(fillPrefix(pattern, today), number, digits);
}

/** Two patterns share a counter today when they fill in the same text, ignoring case (as the server keys it). */
export function sameSeries(a: string, b: string, today: string): boolean {
    return fillPrefix(a, today).toLowerCase() === fillPrefix(b, today).toLowerCase();
}

/** Why the server would refuse the pattern (its exact message), or null. Lengths count characters, like the server. */
export function checkPrefixPattern(pattern: string): string | null {
    if (pattern === '') return 'Enter a prefix.';
    if (Array.from(pattern).length > PREFIX_PATTERN_MAX_CHARS) return 'Use at most 20 characters.';

    let rest = pattern;
    let endsWithDigit = false;
    while (rest.length > 0) {
        const placeholder = PREFIX_PLACEHOLDERS.find((token) => rest.startsWith(token));
        if (placeholder) {
            rest = rest.slice(placeholder.length);
            endsWithDigit = false;
            continue;
        }
        const char = rest[0];
        if (/^[A-Z0-9]$/.test(char) || SEPARATORS.includes(char)) {
            rest = rest.slice(1);
            endsWithDigit = /^[0-9]$/.test(char);
        } else {
            return 'Use capital letters, digits, - / . _ and {year}, {yy}, {month}.';
        }
    }
    if (endsWithDigit) {
        return 'End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.';
    }
    if (pattern.includes('{month}') && !pattern.includes('{year}') && !pattern.includes('{yy}')) {
        return 'Use {month} together with {year} or {yy}.';
    }
    return null;
}

/** Why the server would refuse the digits, or null. */
export function checkDigits(digits: number): string | null {
    return Number.isInteger(digits) && digits >= PADDING_DIGITS.min && digits <= PADDING_DIGITS.max
        ? null
        : 'Pick from 1 to 10 digits.';
}

/** Why the server would refuse the next number (before comparing with existing numbers), or null. */
export function checkNextNumber(number: number): string | null {
    return Number.isInteger(number) && number >= 1 && number <= NEXT_NUMBER_MAX
        ? null
        : 'Pick a number from 1 to 999,999,999.';
}

/** A whole number as typed (surrounding spaces allowed), or NaN: `" 42 "` → 42, `"4.2"` → NaN. */
export function wholeNumber(value: string): number {
    return /^\s*\d+\s*$/.test(value) ? Number(value) : Number.NaN;
}

/** What Save sends for a number field: the whole number, or the text as typed for the server's message. */
export function asNumber(value: string): number | string {
    const number = wholeNumber(value);
    return Number.isNaN(number) ? value : number;
}

/**
 * The message under a field: the server's after a save, else the instant check's while the field
 * differs from what was saved (no noise on a fresh page).
 */
export function fieldHint(
    serverError: string | undefined,
    changed: boolean,
    check: () => string | null,
): string | null {
    return serverError ?? (changed ? check() : null);
}

/**
 * Whether numbers of two filled-in prefixes could print the same text, ignoring case: equal, or one
 * is the other followed only by digits (`PO-` with 2600001 and `PO-26` with 00001 both give
 * `PO-2600001`). Mirrors `numbering::prefixes_can_read_alike`.
 */
export function prefixesReadAlike(a: string, b: string): boolean {
    const followedByDigits = (long: string, short: string) =>
        long.startsWith(short) && /^[0-9]*$/.test(long.slice(short.length));
    const [x, y] = [a.toLowerCase(), b.toLowerCase()];
    return followedByDigits(x, y) || followedByDigits(y, x);
}

/** What a sequence's preview needs: the pattern and numbers as typed, and the saved ones. */
export interface PreviewInput {
    /** The pattern as typed, trimmed. */
    pattern: string;
    savedPattern: string;
    today: string;
    digits: number;
    nextNumber: number;
    /** The next number differs from the saved one. */
    numberChanged: boolean;
    /** The saved pattern's next number today. */
    savedNextNumber: number;
    /** A check beyond the pattern and numbers refuses them (another type's prefix, a number going back). */
    refused?: boolean;
}

/**
 * "Next: P2600042" for the saved prefix (or a typed next number); "Format: XYZ2600001" while the
 * pattern fills in another prefix, whose counter the page doesn't know until it's saved; a dash
 * while something typed is refused, so it never shows a number the server would refuse.
 */
export function numberPreview(input: PreviewInput): string {
    const { pattern, savedPattern, today, digits, nextNumber, numberChanged, savedNextNumber, refused } = input;
    if (refused || checkPrefixPattern(pattern) || checkDigits(digits)) return '—';
    if (numberChanged && checkNextNumber(nextNumber)) return '—';
    if (numberChanged) return `Next: ${previewNumber(pattern, today, nextNumber, digits)}`;
    if (sameSeries(pattern, savedPattern, today)) {
        return `Next: ${previewNumber(pattern, today, savedNextNumber, digits)}`;
    }
    return `Format: ${previewNumber(pattern, today, 1, digits)}`;
}
