import { defaultFilter } from 'cmdk';

/** The kinds of records ⌘K finds, each with its item value prefix and page path. */
export const RECORD_KINDS = {
    product: { prefix: 'product:', path: 'products' },
    contact: { prefix: 'contact:', path: 'contacts' },
} as const;

export type RecordKind = keyof typeof RECORD_KINDS;

/** The cmdk item value of a found record, such as `contact:12`. */
export function recordValue(kind: RecordKind, id: number): string {
    return `${RECORD_KINDS[kind].prefix}${id}`;
}

/** The record a cmdk item value names, or null for a page or company item. */
export function parseRecordValue(value: string): { kind: RecordKind; id: number } | null {
    for (const kind of Object.keys(RECORD_KINDS) as RecordKind[]) {
        const { prefix } = RECORD_KINDS[kind];
        if (value.startsWith(prefix)) {
            const digits = value.slice(prefix.length);
            // Digits only: Number() would also read "0x10", " 12" and "1e3".
            const id = /^\d+$/.test(digits) ? Number(digits) : NaN;
            return Number.isSafeInteger(id) && id > 0 ? { kind, id } : null;
        }
    }

    return null;
}

/** The page of a found record in a company, such as `/alpha/contacts/12`. */
export function recordHref(companyCode: string, kind: RecordKind, id: number): string {
    return `/${companyCode}/${RECORD_KINDS[kind].path}/${id}`;
}

/**
 * cmdk's filter: found records keep the server's order (every one scores the same, so cmdk's sort
 * leaves them as they came); pages and companies are matched as usual.
 */
export function paletteFilter(value: string, search: string, keywords?: string[]): number {
    return parseRecordValue(value) ? 1 : defaultFilter(value, search, keywords);
}
