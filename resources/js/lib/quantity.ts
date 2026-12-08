const quantities = new Intl.NumberFormat('en-US', { maximumFractionDigits: 3 });

/**
 * A quantity string from the server for the screen, without trailing zeros: `"1234.500"` is `1,234.5`. The string goes
 * to `Intl.NumberFormat` as it is, so it never becomes a JS number; anything that isn't a decimal is shown unchanged.
 */
export function formatQuantity(quantity: string): string {
    return /^-?\d+(\.\d+)?$/.test(quantity) ? quantities.format(quantity as `${number}`) : quantity;
}
