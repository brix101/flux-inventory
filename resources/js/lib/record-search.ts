export interface RecordOption {
    value: number;
    label: string;
    /** A second line, such as an email or a SKU. */
    description?: string;
}

/** The search endpoint's URL for a term, such as `/alpha/products/search?q=hex%20bolt`. */
export function recordSearchUrl(url: string, term: string): string {
    const separator = url.includes('?') ? '&' : '?';

    return `${url}${separator}q=${encodeURIComponent(term.trim())}`;
}

/**
 * The server's results in its order, plus the chosen record at the end when they leave it out,
 * so the picker keeps showing its label.
 */
export function withChosenOption(results: RecordOption[], chosen: RecordOption | null | undefined): RecordOption[] {
    if (!chosen || results.some((option) => option.value === chosen.value)) {
        return results;
    }

    return [...results, chosen];
}
