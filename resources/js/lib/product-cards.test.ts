import { describe, expect, it } from 'vite-plus/test';

import { companySettingsText, joinNames, sharedDetailsText } from './product-cards';

describe('sharedDetailsText', () => {
    it('says no other company uses it, without claiming this one does', () => {
        expect(sharedDetailsText([])).toBe('No other company uses it yet. Every company sees the same details.');
    });

    it('names the one other company using it', () => {
        expect(sharedDetailsText([{ name: 'Alpha' }])).toBe(
            'Other companies using it: Alpha. A change here shows there too.',
        );
    });

    it('lists several other companies with commas and a final "and"', () => {
        expect(sharedDetailsText([{ name: 'Alpha' }, { name: 'Gamma' }, { name: 'Delta' }])).toBe(
            'Other companies using it: Alpha, Gamma and Delta. A change here shows there too.',
        );
    });
});

describe('companySettingsText', () => {
    it('names every field a stocked product shows to someone who sees cost', () => {
        expect(companySettingsText('Alpha', { cost: true, reorderLevel: true })).toBe(
            'Sale price, cost, reorder level and purchase unit for Alpha. Other companies set their own.',
        );
    });

    it('leaves out the fields the card hides', () => {
        expect(companySettingsText('Alpha', { cost: false, reorderLevel: true })).toBe(
            'Sale price, reorder level and purchase unit for Alpha. Other companies set their own.',
        );
        expect(companySettingsText('Alpha', { cost: false, reorderLevel: false })).toBe(
            'Sale price and purchase unit for Alpha. Other companies set their own.',
        );
    });
});

describe('joinNames', () => {
    it('joins with commas and a final "and"', () => {
        expect(joinNames([])).toBe('');
        expect(joinNames(['Beta'])).toBe('Beta');
        expect(joinNames(['Beta', 'Gamma'])).toBe('Beta and Gamma');
        expect(joinNames(['Beta', 'Gamma', 'Delta'])).toBe('Beta, Gamma and Delta');
    });
});
