/** Every NUMERIC column for money and quantities is `NUMERIC(14, scale)`. */
const PRECISION = 14;

/**
 * Whether `text` can be the value of a decimal field with `scale` decimals, including half-typed values like `12.`.
 * No signs, letters, separators or exponents; no more whole digits than the column holds. A whole number (scale 0)
 * takes no dot at all, so Enter never sends `30.`.
 */
export function acceptsDecimal(text: string, scale: number): boolean {
    if (scale === 0) {
        return new RegExp(`^\\d{0,${PRECISION}}$`).test(text);
    }
    return new RegExp(`^\\d{0,${PRECISION - scale}}(\\.\\d{0,${scale}})?$`).test(text);
}

/** Pads `12.5` to `12.50` (scale 2) with string work only, so nothing is rounded. An empty value stays empty. */
export function padDecimal(text: string, scale: number): string {
    const match = /^(\d*)(?:\.(\d*))?$/.exec(text);
    if (!match) {
        return text;
    }
    const [, whole, fraction = ''] = match;
    if (whole === '' && fraction === '') {
        return '';
    }
    const digits = whole.replace(/^0+(?=\d)/, '') || '0';

    return scale === 0 ? digits : `${digits}.${fraction.padEnd(scale, '0')}`;
}
