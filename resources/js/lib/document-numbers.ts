/**
 * Settings → Company's Document numbers card (Sprint 13): its rows as the form holds them, what
 * Save sends, and the instant hints that need more than one field, with the server's wording
 * (`numbering::save_document_numbers`). The server checks everything again on save.
 */
import { keepEdits } from './record-save';
import {
    asNumber,
    checkDigits,
    checkNextNumber,
    checkPrefixPattern,
    fillPrefix,
    formatNumber,
    NEXT_NUMBER_MAX,
    numberPreview,
    prefixesReadAlike,
    sameSeries,
    wholeNumber,
} from './sku-format';
import type { DocumentNumbering } from '@/types/settings';

/** One row as typed, numbers included. */
export interface DocumentRowData {
    prefix: string;
    padding: string;
    next_number: string;
}

/** The rows by code. */
export type DocumentRows = Record<string, DocumentRowData>;

/** What Save sends for a changed row: only its changed fields. */
export interface DocumentRowRequest {
    prefix?: string;
    padding?: number | string;
    next_number?: number | string | null;
}

/** The form's rows from the server's. */
export function documentRows(numberings: DocumentNumbering[]): DocumentRows {
    return Object.fromEntries(
        numberings.map((row) => [
            row.code,
            { prefix: row.prefix, padding: String(row.padding), next_number: String(row.nextNumber) },
        ]),
    );
}

/**
 * The changed rows, keyed by code, each with only its changed fields (the server keeps the rest);
 * `null` when nothing changed, so Save leaves the card out. Odd input goes as typed, for the
 * server's message.
 */
export function changedDocumentRows(
    rows: DocumentRows,
    baseline: DocumentRows,
): Record<string, DocumentRowRequest> | null {
    const changed: Record<string, DocumentRowRequest> = {};
    for (const [code, row] of Object.entries(rows)) {
        const saved = baseline[code];
        if (!saved) continue;
        const request: DocumentRowRequest = {};
        if (row.prefix !== saved.prefix) request.prefix = row.prefix;
        if (row.padding !== saved.padding) request.padding = asNumber(row.padding);
        if (row.next_number !== saved.next_number) {
            request.next_number = row.next_number.trim() === '' ? null : asNumber(row.next_number);
        }
        if (Object.keys(request).length > 0) changed[code] = request;
    }
    return Object.keys(changed).length > 0 ? changed : null;
}

/**
 * The rows after the server answered: per row and field, what the user hasn't touched since `sent`
 * takes the server's `latest` value (the next number of a new prefix); edits made during the save
 * are kept.
 */
export function keepRowEdits(current: DocumentRows, sent: DocumentRows, latest: DocumentRows): DocumentRows {
    return Object.fromEntries(
        Object.entries(latest).map(([code, row]) => [
            code,
            current[code] && sent[code] ? keepEdits(current[code], sent[code], row) : row,
        ]),
    );
}

/**
 * Why the server would refuse a changed prefix because another type's (as typed now) could print
 * the same numbers: "Already used by Purchase orders.", or null. Like the server, only a changed
 * prefix gets it, and the first clashing type in registry order is named.
 */
export function prefixClash(
    code: string,
    rows: DocumentRows,
    baseline: DocumentRows,
    numberings: DocumentNumbering[],
    today: string,
): string | null {
    const pattern = rows[code]?.prefix.trim() ?? '';
    if (pattern === baseline[code]?.prefix.trim() || checkPrefixPattern(pattern)) return null;
    const filled = fillPrefix(pattern, today);
    const other = numberings.find(
        (row) =>
            row.code !== code &&
            rows[row.code] !== undefined &&
            prefixesReadAlike(filled, fillPrefix(rows[row.code].prefix.trim(), today)),
    );
    return other ? `Already used by ${other.label}.` : null;
}

/**
 * Why the server would refuse a next number below the saved one for the same filled-in prefix:
 * "PO2600011 may already be used. Pick 12 or more.", or null. Another prefix's counter isn't known
 * until it's saved, so it isn't checked here.
 */
export function nextNumberGoesBack(row: DocumentRowData, saved: DocumentNumbering, today: string): string | null {
    const pattern = row.prefix.trim();
    const number = wholeNumber(row.next_number);
    const digits = wholeNumber(row.padding);
    if (checkPrefixPattern(pattern) || checkDigits(digits) || checkNextNumber(number)) return null;
    if (!sameSeries(pattern, saved.prefix, today) || number >= saved.nextNumber) return null;
    const used = formatNumber(fillPrefix(pattern, today), saved.nextNumber - 1, digits);
    return saved.nextNumber > NEXT_NUMBER_MAX
        ? `${used} may already be used, and the next number can't go past 999,999,999.`
        : `${used} may already be used. Pick ${saved.nextNumber} or more.`;
}

/**
 * A row's preview while editing: "Next: PO2600012", "Format: PO/26/0001", or a dash while the
 * server would refuse the row, including a prefix clashing with another type's and a next number
 * going back.
 */
export function rowPreview(
    code: string,
    rows: DocumentRows,
    baseline: DocumentRows,
    numberings: DocumentNumbering[],
    today: string,
): string {
    const row = rows[code];
    const saved = numberings.find((numbering) => numbering.code === code);
    if (!row || !saved || !baseline[code]) return '—';
    return numberPreview({
        pattern: row.prefix.trim(),
        savedPattern: saved.prefix,
        today,
        digits: wholeNumber(row.padding),
        nextNumber: wholeNumber(row.next_number),
        numberChanged: row.next_number !== baseline[code].next_number,
        savedNextNumber: saved.nextNumber,
        refused:
            prefixClash(code, rows, baseline, numberings, today) !== null ||
            nextNumberGoesBack(row, saved, today) !== null,
    });
}
