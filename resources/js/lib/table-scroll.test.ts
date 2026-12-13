import { describe, expect, it } from 'vite-plus/test';

import {
    TABLE_BOTTOM_ROOM,
    TABLE_MIN_HEIGHT,
    isStuck,
    scrollEdges,
    stableViewport,
    tableMaxHeight,
} from './table-scroll';

describe('scrollEdges', () => {
    it('shows no shadow when the table fits', () => {
        expect(scrollEdges({ scrollLeft: 0, scrollWidth: 800, clientWidth: 800 })).toEqual({
            left: false,
            right: false,
        });
    });

    it('shows the right shadow at the start of a wide table', () => {
        expect(scrollEdges({ scrollLeft: 0, scrollWidth: 1200, clientWidth: 800 })).toEqual({
            left: false,
            right: true,
        });
    });

    it('shows both shadows in the middle', () => {
        expect(scrollEdges({ scrollLeft: 200, scrollWidth: 1200, clientWidth: 800 })).toEqual({
            left: true,
            right: true,
        });
    });

    it('shows the left shadow at the end, allowing a fractional pixel', () => {
        expect(scrollEdges({ scrollLeft: 399.5, scrollWidth: 1200, clientWidth: 800 })).toEqual({
            left: true,
            right: false,
        });
    });
});

describe('isStuck', () => {
    it('is not stuck before scrolling', () => {
        expect(isStuck(0, 0, 0)).toBe(false);
    });

    it('is stuck once the link column reaches the left edge', () => {
        expect(isStuck(120, 0, 0)).toBe(true);
        expect(isStuck(120, 40, 40)).toBe(true);
    });

    it('is not stuck while a column before it (Image) is still sliding away', () => {
        expect(isStuck(20, 36, 0)).toBe(false);
    });
});

describe('tableMaxHeight', () => {
    it('fills the viewport below the table, leaving room for the pagination', () => {
        expect(tableMaxHeight(900, 250)).toBe(900 - 250 - TABLE_BOTTOM_ROOM);
    });

    it('never goes below the minimum on a short screen', () => {
        expect(tableMaxHeight(667, 420)).toBe(TABLE_MIN_HEIGHT);
    });

    it("also leaves the inset layout's bottom margin free", () => {
        expect(tableMaxHeight(900, 250, 8)).toBe(900 - 250 - TABLE_BOTTOM_ROOM - 8);
    });

    it('keeps the minimum with a bottom margin too', () => {
        expect(tableMaxHeight(667, 420, 8)).toBe(TABLE_MIN_HEIGHT);
    });
});

describe('stableViewport', () => {
    const phone = { width: 375, height: 667 };

    it('takes the first viewport', () => {
        expect(stableViewport(null, phone)).toBe(phone);
    });

    it('keeps the previous one when the address bar slides (small height-only change)', () => {
        expect(stableViewport(phone, { width: 375, height: 727 })).toBe(phone);
        expect(stableViewport(phone, { width: 375, height: 600 })).toBe(phone);
    });

    it('takes a real resize: a new width or a large height change', () => {
        expect(stableViewport(phone, { width: 667, height: 375 })).toEqual({ width: 667, height: 375 });
        expect(stableViewport(phone, { width: 375, height: 400 })).toEqual({ width: 375, height: 400 });
    });
});
