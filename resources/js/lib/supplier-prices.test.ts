import { describe, expect, it } from 'vite-plus/test';

import { leadTimeText, usedByText } from './supplier-prices';

describe('usedByText', () => {
    it('names one company or several', () => {
        expect(usedByText([{ id: 2, name: 'Beta Trading' }])).toBe('Beta Trading also buys this.');
        expect(
            usedByText([
                { id: 2, name: 'Beta' },
                { id: 3, name: 'Gamma' },
            ]),
        ).toBe('Beta and Gamma also buy this.');
    });
});

describe('leadTimeText', () => {
    it('reads days, a single day and none', () => {
        expect(leadTimeText(7)).toBe('7 days');
        expect(leadTimeText(1)).toBe('1 day');
        expect(leadTimeText(0)).toBe('0 days');
        expect(leadTimeText(null)).toBe('—');
    });
});
