import { describe, expect, it } from 'vite-plus/test';

import { notificationText } from './notifications';
import type { NotificationLine } from '@/types/notes';

function late(changes: Partial<NotificationLine> = {}): NotificationLine {
    return {
        id: 9,
        company: { id: 1, name: 'Alpha Trading', code: 'alpha', currency: 'PHP' },
        kind: 'late',
        actorName: 'System',
        recordType: 'purchase_order',
        label: 'PO2600004',
        data: { number: 'PO2600004', supplier: 'Acme Supply', expectedDate: '2026-12-10' },
        readAt: null,
        createdAt: '2026-12-12T23:00:00Z',
        ...changes,
    };
}

describe('notificationText for a late PO, edges', () => {
    it('drops the leading zero of the day and names every month', () => {
        expect(notificationText(late({ data: { number: 'PO1', expectedDate: '2026-12-05' } })).sentence).toBe(
            'PO1 is late (expected 5 Dec)',
        );
        const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
        months.forEach((name, index) => {
            const month = String(index + 1).padStart(2, '0');
            expect(notificationText(late({ data: { number: 'PO1', expectedDate: `2026-${month}-28` } })).sentence).toBe(
                `PO1 is late (expected 28 ${name})`,
            );
        });
    });

    it('reads the last and first day of a month as written in any browser zone', () => {
        expect(notificationText(late({ data: { number: 'PO1', expectedDate: '2026-12-31' } })).sentence).toBe(
            'PO1 is late (expected 31 Dec)',
        );
        expect(notificationText(late({ data: { number: 'PO1', expectedDate: '2026-03-01' } })).sentence).toBe(
            'PO1 is late (expected 1 Mar)',
        );
    });

    it('shows a malformed date as it came rather than an invalid one', () => {
        const sentence = notificationText(late({ data: { number: 'PO1', expectedDate: '2026-13-40' } })).sentence;
        expect(sentence).toBe('PO1 is late (expected 2026-13-40)');
        expect(sentence).not.toContain('undefined');
        expect(sentence).not.toContain('NaN');
    });

    it('falls back to the label when the number is missing', () => {
        expect(notificationText(late({ data: { supplier: 'Acme Supply' } })).sentence).toBe(
            'PO2600004 from Acme Supply is late',
        );
    });

    it('never leaks data left on a redacted line', () => {
        const hidden = late({ label: null });
        const text = notificationText(hidden);
        expect(text).toEqual({ sentence: 'A purchase order is late', detail: null });
        expect(text.sentence).not.toContain('PO2600004');
        expect(text.sentence).not.toContain('Acme');
    });

    it('never shows an amount or the actor on a late line', () => {
        const sentence = notificationText(
            late({ data: { number: 'PO1', amount: '75000.00', expectedDate: '2026-12-10' } }),
        ).sentence;
        expect(sentence).toBe('PO1 is late (expected 10 Dec)');
        expect(sentence).not.toContain('System');
    });
});
