import { describe, expect, it } from 'vite-plus/test';

import { todayIn } from './dates';

describe('todayIn', () => {
    it('gives the date in the timezone as YYYY-MM-DD', () => {
        expect(todayIn('UTC', new Date('2026-03-04T10:00:00Z'))).toBe('2026-03-04');
    });

    it('differs from UTC late at night in Asia/Manila', () => {
        const lateUtc = new Date('2026-12-05T17:30:00Z');

        expect(todayIn('UTC', lateUtc)).toBe('2026-12-05');
        expect(todayIn('Asia/Manila', lateUtc)).toBe('2026-12-06');
    });

    it('rolls the year over', () => {
        expect(todayIn('Asia/Manila', new Date('2026-12-31T16:00:00Z'))).toBe('2027-01-01');
    });
});

describe('todayIn around midnight (tester)', () => {
    it('is still yesterday west of UTC early in the UTC morning', () => {
        expect(todayIn('America/New_York', new Date('2026-03-04T03:00:00Z'))).toBe('2026-03-03');
    });

    it('turns over exactly at local midnight in Manila (UTC+8)', () => {
        expect(todayIn('Asia/Manila', new Date('2026-03-04T15:59:59Z'))).toBe('2026-03-04');
        expect(todayIn('Asia/Manila', new Date('2026-03-04T16:00:00Z'))).toBe('2026-03-05');
    });

    it('handles half-hour offsets and leap days', () => {
        expect(todayIn('Asia/Kolkata', new Date('2028-02-28T18:30:00Z'))).toBe('2028-02-29');
    });

    it('follows daylight saving time', () => {
        // New York is UTC-4 in July: 03:59Z is still the 3rd, 04:00Z is the 4th.
        expect(todayIn('America/New_York', new Date('2026-07-04T03:59:00Z'))).toBe('2026-07-03');
        expect(todayIn('America/New_York', new Date('2026-07-04T04:00:00Z'))).toBe('2026-07-04');
    });
});
