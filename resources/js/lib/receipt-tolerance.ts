/** Mirrors the server's message for the Receiving card's tolerance field. */
export const TOLERANCE_MESSAGE = 'Enter a percentage from 0 to 100, with up to 2 decimals.';

/**
 * The over-receipt tolerance as typed (`DecimalInput` with scale 2 keeps out signs, letters and a
 * third decimal), checked with string work only: blank or above 100 gets the server's message. A
 * leading `+` passes, as the server's `decimal` rule allows it.
 */
export function checkTolerance(text: string): string | null {
    const match = /^\+?(\d*)(?:\.(\d{0,2}))?$/.exec(text.trim());
    if (!match || (match[1] === '' && (match[2] ?? '') === '')) {
        return TOLERANCE_MESSAGE;
    }
    const whole = match[1].replace(/^0+(?=\d)/, '');
    const fraction = match[2] ?? '';
    const overHundred = whole.length > 3 || (whole.length === 3 && (whole > '100' || /[1-9]/.test(fraction)));

    return overHundred ? TOLERANCE_MESSAGE : null;
}
