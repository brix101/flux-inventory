import { formatMoney } from './money';
import type { NoteRecordType, NotificationLine } from '@/types/notes';

/** What a line says: the sentence, and the note's start under it for a mention. */
export interface NotificationText {
    sentence: string;
    detail: string | null;
}

const NOUNS: Record<NoteRecordType, string> = { product: 'product', partner: 'contact' };

/** The most the bell's badge shows. */
const MAX_BADGE = 99;

/** The bell's badge: the count, or "99+" above 99. */
export function badgeCount(count: number): string {
    return count > MAX_BADGE ? `${MAX_BADGE}+` : String(count);
}

/**
 * What the line is about: "Hex bolt M8", or "PO-2026-00012 (₱75,000.00)" once documents carry a
 * number and amount (in the line's company currency). When the reader may no longer view the
 * record the server sends no label and no data, and the line only says "a product in Alpha Trading".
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
 * Acme Supply: Their terms changed", or the redacted "Ana mentioned you on a product in Alpha Trading".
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
        default:
            return { sentence: `${line.actorName} notified you about ${about}`, detail: null };
    }
}

/** The URL that opens a line: marks it read and goes to the record in its own company. */
export function openNotificationUrl(companyCode: string, id: number): string {
    return `/${companyCode}/notifications/${id}`;
}
