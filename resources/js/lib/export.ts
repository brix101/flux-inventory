import type { ListQuery } from '@/types/list';

/** Where a list is, rather than what it shows: an export always covers every page. */
const POSITION_KEYS = ['page', 'cursor'];

/** The name a download gets when the server sends none. */
export const FALLBACK_FILE_NAME = 'export.xlsx';

/**
 * The export URL for a list at `path` showing `filters`: `/alpha/products/export?search=bolt&sort=-sku`.
 * It keeps the search, filters, sort, group by and page size, and drops the page (and the audit
 * log's cursor) and empty values.
 */
export function exportUrl(path: string, filters: ListQuery): string {
    const query: Record<string, string> = {};

    for (const [key, value] of Object.entries(filters)) {
        if (POSITION_KEYS.includes(key) || value === null || value === undefined) continue;
        const text = String(value).trim();
        if (text === '') continue;
        query[key] = text;
    }
    const search = new URLSearchParams(query).toString();

    return search ? `${path}/export?${search}` : `${path}/export`;
}

/**
 * The file name in a `Content-Disposition` header: the RFC 5987 `filename*` when there is one,
 * else `filename` (quoted or not). Any folder part is dropped; `null` when there's no name.
 */
export function fileNameFrom(disposition: string | null | undefined): string | null {
    if (!disposition) return null;

    const extended = /filename\*\s*=\s*([^']*)'[^']*'([^;]+)/i.exec(disposition);
    if (extended) {
        try {
            return baseName(decodeURIComponent(extended[2].trim().replace(/^"|"$/g, '')));
        } catch {
            // A malformed escape: fall back to the plain name.
        }
    }

    const plain = /filename\s*=\s*(?:"((?:\\.|[^"\\])*)"|([^;]+))/i.exec(disposition);
    if (!plain) return null;
    const name = plain[1] !== undefined ? plain[1].replace(/\\(.)/g, '$1') : plain[2].trim();

    return baseName(name);
}

function baseName(name: string): string | null {
    const base = name.split(/[\\/]/).pop()?.trim() ?? '';

    return base === '' ? null : base;
}

/**
 * The message to show when an export is refused: the first validation error (422, like "More than
 * 10,000 rows. Narrow the filters."), else the server's `message` (403), else a generic one. Too
 * many exports (429) always get our own wording.
 */
export function exportErrorMessage(status: number, body: unknown): string {
    // The throttle's own message is "Too Many Requests".
    if (status === 429) return 'Too many exports. Try again in a minute.';

    if (body && typeof body === 'object') {
        const { errors, message } = body as { errors?: unknown; message?: unknown };
        if (errors && typeof errors === 'object') {
            for (const value of Object.values(errors)) {
                const first = Array.isArray(value) ? value[0] : value;
                if (typeof first === 'string' && first !== '') return first;
            }
        }
        if (typeof message === 'string' && message !== '') return message;
    }

    if (status === 403) return 'You may not export this list.';
    if (status === 401) return 'Your session has ended. Log in again to export.';

    return 'The export failed. Try again.';
}
