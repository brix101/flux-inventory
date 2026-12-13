import { formatMoney } from './money';
import type { NoteRecordType, NotificationLine } from '@/types/notes';

/** What a line says: the sentence, and the note's start under it for a mention. */
export interface NotificationText {
    sentence: string;
    detail: string | null;
}

const NOUNS: Record<NoteRecordType, string> = {
    product: 'product',
    partner: 'contact',
    purchase_order: 'purchase order',
    requisition: 'requisition',
};

/** The most the bell's badge shows. */
const MAX_BADGE = 99;

/** The bell's badge: the count, or "99+" above 99. */
export function badgeCount(count: number): string {
    return count > MAX_BADGE ? `${MAX_BADGE}+` : String(count);
}

/**
 * What the line is about: "Hex bolt M8", "REQ2600003" for a document with a number (requisitions
 * carry no amount), or "PO2600012 (₱75,000.00)" with an amount (in the line's company currency).
 * When the reader may no longer view the record the server sends no label and no data, and the
 * line only says "a product in Alpha Trading".
 */
function subject(line: NotificationLine): string {
    if (line.label === null) {
        return `a ${NOUNS[line.recordType] ?? 'record'} in ${line.company.name}`;
    }
    const amount = line.data.amount ? ` (${formatMoney(line.data.amount, line.company.currency)})` : '';

    return `${line.data.number ?? line.label}${amount}`;
}

/**
 * The line's text, built when read: "Ana mentioned you on Hex bolt M8", "Ana asked you to check
 * Acme Supply: Their terms changed", "Ana asked you to approve PO2600012 (₱75,000.00)", or the
 * redacted "Ana mentioned you on a product in Alpha Trading".
 */
export function notificationText(line: NotificationLine): NotificationText {
    const about = subject(line);
    switch (line.kind) {
        case 'mentioned':
            return {
                sentence: `${line.actorName} mentioned you on ${about}`,
                detail: line.data.excerpt || null,
            };
        case 'check_requested':
            return {
                sentence: line.data.message
                    ? `${line.actorName} asked you to check ${about}: ${line.data.message}`
                    : `${line.actorName} asked you to check ${about}`,
                detail: null,
            };
        case 'approval_requested':
            return { sentence: `${line.actorName} asked you to approve ${about}`, detail: null };
        case 'approval_decided':
            return { sentence: decisionSentence(line, about), detail: null };
        case 'late':
            return { sentence: lateSentence(line), detail: null };
        default:
            return { sentence: `${line.actorName} notified you about ${about}`, detail: null };
    }
}

/**
 * "Ben approved PO2600012", "Ben refused PO2600012: Price too high". The decision survives
 * redaction ("Ben refused a purchase order in Alpha Trading"); the reason doesn't.
 */
function decisionSentence(line: NotificationLine, about: string): string {
    switch (line.decision) {
        case 'approved':
            return `${line.actorName} approved ${about}`;
        case 'refused':
            return line.data.reason
                ? `${line.actorName} refused ${about}: ${line.data.reason}`
                : `${line.actorName} refused ${about}`;
        default:
            return `${line.actorName} decided on ${about}`;
    }
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** A calendar day as a late line names it: "2026-12-10" → "10 Dec". Read as written, never through a timezone. */
function shortDay(day: string): string {
    const [, month, date] = day.split('-').map(Number);
    const name = MONTHS[month - 1];

    return name && date ? `${date} ${name}` : day;
}

/**
 * "PO2600004 from Acme Supply is late (expected 10 Dec)", sent by the system. Redacted, it names
 * neither the PO nor the supplier: "A purchase order is late".
 */
function lateSentence(line: NotificationLine): string {
    if (line.label === null) {
        return 'A purchase order is late';
    }
    const from = line.data.supplier ? ` from ${line.data.supplier}` : '';
    const expected = line.data.expectedDate ? ` (expected ${shortDay(line.data.expectedDate)})` : '';

    return `${line.data.number ?? line.label}${from} is late${expected}`;
}

/** The URL that opens a line: marks it read and goes to the record in its own company. */
export function openNotificationUrl(companyCode: string, id: number): string {
    return `/${companyCode}/notifications/${id}`;
}
