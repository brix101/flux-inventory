/**
 * The Receive page's lines (`components/receiving/receipt-lines.tsx`), as pure helpers: the typed quantities, Receive
 * all, what the form sends, and the line's "Up to" hint. Quantities are strings with up to 3 decimals; they are
 * compared as whole thousandths (`BigInt`), never as JS numbers, and nothing here adds them up: the server sends
 * each line's remaining and receivable quantities.
 */
import type { ReceiptFormLine, ReceiveLine } from '@/types/receiving';

/** The typed "Receive now" quantity of each line, by the PO line's id; `''` until typed. */
export type ReceiveQuantities = Record<number, string>;

/** Every line empty: "Receive now" starts blank, so nothing is received by accident. */
export function emptyQuantities(lines: ReceiveLine[]): ReceiveQuantities {
    return Object.fromEntries(lines.map((line) => [line.id, '']));
}

/** A quantity in thousandths, or `null` when it isn't a plain decimal with at most 3 decimals. */
export function thousandths(quantity: string): bigint | null {
    const match = /^(\d*)(?:\.(\d{0,3}))?$/.exec(quantity.trim());
    if (!match || (match[1] === '' && (match[2] ?? '') === '')) return null;
    const [, whole, fraction = ''] = match;
    return BigInt(whole || '0') * 1000n + BigInt(fraction.padEnd(3, '0'));
}

/** Whether a line has something to receive: a quantity above 0. */
export function hasQuantity(quantity: string | undefined): boolean {
    const amount = thousandths(quantity ?? '');
    return amount !== null && amount > 0n;
}

/**
 * Receive all: each line's remaining quantity (ordered − received), the user then adjusts the ones that differ. A line
 * with nothing remaining stays empty.
 */
export function receiveAll(lines: ReceiveLine[]): ReceiveQuantities {
    return Object.fromEntries(lines.map((line) => [line.id, hasQuantity(line.remaining) ? line.remaining : '']));
}

/** Whether every line already holds its remaining quantity: Receive all would change nothing. */
export function isAllFilled(lines: ReceiveLine[], quantities: ReceiveQuantities): boolean {
    const all = receiveAll(lines);
    return lines.every((line) => sameQuantity(quantities[line.id] ?? '', all[line.id] ?? ''));
}

function sameQuantity(a: string, b: string): boolean {
    const [x, y] = [thousandths(a), thousandths(b)];
    if (x === null || y === null) return a.trim() === b.trim();
    return x === y;
}

/**
 * The form's lines, every PO line in page order (so an error on `lines.{i}.quantity` lands on row `i`): an empty
 * quantity is sent as `null`, which the server skips like 0. Each line also carries what the page showed as received,
 * so the server refuses the post when someone received against the PO since the page was opened.
 */
export function receiptPayload(lines: ReceiveLine[], quantities: ReceiveQuantities): ReceiptFormLine[] {
    return lines.map((line) => {
        const quantity = (quantities[line.id] ?? '').trim();
        return { id: line.id, quantity: quantity === '' ? null : quantity, received: line.received };
    });
}

/** Whether a typed quantity is over what the line may still take (`receivable`, the tolerance included). */
export function isOverCap(line: ReceiveLine, quantity: string): boolean {
    const typed = thousandths(quantity);
    const cap = thousandths(line.receivable);
    return typed !== null && cap !== null && typed > cap;
}

/** Whether the line can take nothing more: received up to its maximum. */
export function isFull(line: ReceiveLine): boolean {
    return !hasQuantity(line.receivable);
}
