const AMOUNT = /^-?\d+(\.\d+)?$/;

const formatters = new Map<string, Intl.NumberFormat>();

/**
 * The currency's formatter, or `null` when `Intl` refuses the code (empty, or not three letters). With a
 * `scale`, it shows the currency's own decimals and up to `scale` when the amount has them.
 */
function formatter(currency: string, scale?: number): Intl.NumberFormat | null {
    const key = `${currency}:${scale ?? ''}`;
    let format = formatters.get(key);
    if (!format) {
        try {
            const options: Intl.NumberFormatOptions = { style: 'currency', currency, currencyDisplay: 'narrowSymbol' };
            if (scale !== undefined) {
                const own = new Intl.NumberFormat('en-US', options).resolvedOptions().minimumFractionDigits ?? 2;
                options.minimumFractionDigits = Math.min(own, scale);
                options.maximumFractionDigits = scale;
            }
            format = new Intl.NumberFormat('en-US', options);
        } catch {
            return null;
        }
        formatters.set(key, format);
    }
    return format;
}

/**
 * Shows an amount string from the server in the company's currency: `formatMoney('1234.5', 'PHP')` is `₱1,234.50`.
 * The string goes to `Intl.NumberFormat` as it is, which formats decimal strings exactly; it never becomes a JS number.
 * By default it shows the currency's own decimals (2 for PHP), for amounts and totals. `scale` (4 for unit prices
 * and costs) allows more, shown only when the amount has them: `395.0000` is `₱395.00`, `60.7550` is `₱60.755`.
 * Extra zeros are dropped, never digits: the server sends at most `scale` decimals, so nothing is rounded.
 * A currency code `Intl` doesn't accept shows the code before the number (`XY 12.00`) instead of failing.
 */
export function formatMoney(amount: string, currency: string, scale?: number): string {
    if (!AMOUNT.test(amount)) {
        return amount;
    }
    const format = formatter(currency, scale);
    if (!format) {
        const number = new Intl.NumberFormat('en-US', {
            minimumFractionDigits: Math.min(2, scale ?? 2),
            maximumFractionDigits: scale ?? 2,
        }).format(amount as `${number}`);
        return currency ? `${currency} ${number}` : number;
    }
    return format.format(amount as `${number}`);
}

/** The currency's symbol, such as `₱` for PHP, for money fields; the code itself when `Intl` has none. */
export function currencySymbol(currency: string): string {
    return (
        formatter(currency)
            ?.formatToParts(0)
            .find((part) => part.type === 'currency')?.value ?? currency
    );
}

/** An amount string without the zeros that don't change its value: `12.5000` is `12.5`, `0.0` is `0`. */
function normalizedAmount(amount: string): string {
    const text = amount.trim();
    if (!AMOUNT.test(text)) {
        return text;
    }
    const [whole, fraction = ''] = text.split('.');
    const digits = whole.replace(/^(-?)0+(?=\d)/, '$1');
    const decimals = fraction.replace(/0+$/, '');
    const normalized = decimals ? `${digits}.${decimals}` : digits;
    return normalized === '-0' ? '0' : normalized;
}

/**
 * Whether two amount strings are the same amount whatever their scale, as the server compares
 * prices: `sameAmount('12.5', '12.5000')` is true. Blank is no amount. Text only, no arithmetic.
 */
export function sameAmount(a: string, b: string): boolean {
    return normalizedAmount(a) === normalizedAmount(b);
}
