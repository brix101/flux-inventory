import { describe, expect, it } from 'vite-plus/test';

import { badgeCount, notificationText, openNotificationUrl } from './notifications';
import type { NotificationLine } from '@/types/notes';

function line(changes: Partial<NotificationLine> = {}): NotificationLine {
    return {
        id: 7,
        company: { id: 1, name: 'Alpha Trading', code: 'alpha', currency: 'PHP' },
        kind: 'mentioned',
        actorName: 'Ana',
        recordType: 'product',
        label: 'Hex bolt M8',
        data: { excerpt: 'Two boxes short.' },
        readAt: null,
        createdAt: '2026-12-10T08:00:00Z',
        ...changes,
    };
}

describe('notificationText', () => {
    it('says who mentioned you on what, with the note under it', () => {
        expect(notificationText(line())).toEqual({
            sentence: 'Ana mentioned you on Hex bolt M8',
            detail: 'Two boxes short.',
        });
    });

    it('drops the record and the note when the reader can no longer view it', () => {
        expect(notificationText(line({ label: null, data: {} }))).toEqual({
            sentence: 'Ana mentioned you on a product in Alpha Trading',
            detail: null,
        });
    });

    it('says who asked you to check what, with the message', () => {
        const asked = line({
            kind: 'check_requested',
            recordType: 'partner',
            label: 'Acme Supply',
            data: { message: 'Their terms changed' },
        });
        expect(notificationText(asked)).toEqual({
            sentence: 'Ana asked you to check Acme Supply: Their terms changed',
            detail: null,
        });
        expect(notificationText({ ...asked, data: {} }).sentence).toBe('Ana asked you to check Acme Supply');
    });

    it('redacts a check request on a contact the reader can no longer view', () => {
        const asked = line({ kind: 'check_requested', recordType: 'partner', label: null, data: {} });
        expect(notificationText(asked).sentence).toBe('Ana asked you to check a contact in Alpha Trading');
    });

    it('names the system when nobody caused it', () => {
        expect(notificationText(line({ actorName: 'System', data: {} })).sentence).toBe(
            'System mentioned you on Hex bolt M8',
        );
    });

    it("names a document by its number with the amount in the company's currency", () => {
        const sentence = notificationText(
            line({ label: 'PO', data: { number: 'PO-2026-00012', amount: '75000.00' } }),
        ).sentence;
        expect(sentence).toBe('Ana mentioned you on PO-2026-00012 (₱75,000.00)');
        expect(notificationText(line({ label: null, data: {} })).sentence).not.toContain('₱');
    });
});

describe('approval notifications', () => {
    const order = { recordType: 'purchase_order' as const, label: 'PO2600012' };

    it('asks you to approve a document with its amount in the company currency', () => {
        const asked = line({
            ...order,
            kind: 'approval_requested',
            data: { number: 'PO2600012', amount: '75000.00' },
        });
        expect(notificationText(asked)).toEqual({
            sentence: 'Ana asked you to approve PO2600012 (₱75,000.00)',
            detail: null,
        });
    });

    it('says who approved or refused, with the reason', () => {
        const decided = line({
            ...order,
            kind: 'approval_decided',
            actorName: 'Ben',
            decision: 'approved',
            data: { number: 'PO2600012' },
        });
        expect(notificationText(decided).sentence).toBe('Ben approved PO2600012');
        const refused = {
            ...decided,
            decision: 'refused' as const,
            data: { number: 'PO2600012', reason: 'Price too high' },
        };
        expect(notificationText(refused).sentence).toBe('Ben refused PO2600012: Price too high');
    });

    it('drops the number, amount and reason when the reader can no longer view the document', () => {
        const hidden = { ...order, label: null, data: {} };
        expect(notificationText(line({ ...hidden, kind: 'approval_requested' })).sentence).toBe(
            'Ana asked you to approve a purchase order in Alpha Trading',
        );
        expect(
            notificationText(line({ ...hidden, kind: 'approval_decided', actorName: 'Ben', decision: 'approved' }))
                .sentence,
        ).toBe('Ben approved a purchase order in Alpha Trading');
        expect(
            notificationText(line({ ...hidden, kind: 'approval_decided', actorName: 'Ben', decision: 'refused' }))
                .sentence,
        ).toBe('Ben refused a purchase order in Alpha Trading');
    });

    it('says which PO is late, from whom and since when', () => {
        const late = line({
            ...order,
            kind: 'late',
            actorName: 'System',
            label: 'PO2600004',
            data: { number: 'PO2600004', supplier: 'Acme Supply', expectedDate: '2026-12-10' },
        });
        expect(notificationText(late)).toEqual({
            sentence: 'PO2600004 from Acme Supply is late (expected 10 Dec)',
            detail: null,
        });
        // The day is read as written, never shifted by a timezone.
        expect(notificationText({ ...late, data: { ...late.data, expectedDate: '2027-01-01' } }).sentence).toBe(
            'PO2600004 from Acme Supply is late (expected 1 Jan)',
        );
        expect(notificationText({ ...late, data: { number: 'PO2600004' } }).sentence).toBe('PO2600004 is late');
    });

    it('names neither the PO nor the supplier when the reader can no longer view it', () => {
        const hidden = line({ ...order, kind: 'late', actorName: 'System', label: null, data: {} });
        expect(notificationText(hidden)).toEqual({ sentence: 'A purchase order is late', detail: null });
    });
});

describe('requisition approval notifications', () => {
    const requisition = { recordType: 'requisition' as const, label: 'REQ2600003' };

    it('asks you to approve a requisition by its number, without an amount', () => {
        const asked = line({ ...requisition, kind: 'approval_requested', data: { number: 'REQ2600003' } });
        expect(notificationText(asked)).toEqual({
            sentence: 'Ana asked you to approve REQ2600003',
            detail: null,
        });
        expect(notificationText(asked).sentence).not.toContain('₱');
    });

    it('says who approved or refused it, with the reason', () => {
        const decided = line({
            ...requisition,
            kind: 'approval_decided',
            actorName: 'Ben',
            decision: 'approved',
            data: { number: 'REQ2600003' },
        });
        expect(notificationText(decided).sentence).toBe('Ben approved REQ2600003');
        expect(
            notificationText({
                ...decided,
                decision: 'refused',
                data: { number: 'REQ2600003', reason: 'Order next month' },
            }).sentence,
        ).toBe('Ben refused REQ2600003: Order next month');
    });

    it('names neither the number nor the reason when the reader can no longer view requisitions', () => {
        const hidden = { ...requisition, label: null, data: {} };
        expect(notificationText(line({ ...hidden, kind: 'approval_requested' })).sentence).toBe(
            'Ana asked you to approve a requisition in Alpha Trading',
        );
        expect(
            notificationText(line({ ...hidden, kind: 'approval_decided', actorName: 'Ben', decision: 'approved' }))
                .sentence,
        ).toBe('Ben approved a requisition in Alpha Trading');
        expect(
            notificationText(line({ ...hidden, kind: 'approval_decided', actorName: 'Ben', decision: 'refused' }))
                .sentence,
        ).toBe('Ben refused a requisition in Alpha Trading');
    });
});

describe('badgeCount', () => {
    it('shows the count up to 99, then 99+', () => {
        expect(badgeCount(1)).toBe('1');
        expect(badgeCount(99)).toBe('99');
        expect(badgeCount(100)).toBe('99+');
        expect(badgeCount(2500)).toBe('99+');
    });
});

describe('openNotificationUrl', () => {
    it("opens through the current company's URL", () => {
        expect(openNotificationUrl('beta', 12)).toBe('/beta/notifications/12');
    });
});
