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
