import { describe, expect, it } from 'vite-plus/test';

import { companySettingsText, joinNames, sharedDetailsText } from './product-cards';

describe('sharedDetailsText', () => {
    it('says only this company uses it when no other does', () => {
        expect(sharedDetailsText('Alpha', [])).toBe(
            'Only Alpha uses it so far. Other companies would see the same details.',
        );
    });

    it('says "both" with one other company, this one first', () => {
        expect(sharedDetailsText('Alpha', [{ name: 'Beta' }])).toBe(
            'Used by Alpha and Beta: a change here updates both.',
        );
    });

    it('says "all of them" with two other companies', () => {
        expect(sharedDetailsText('Alpha', [{ name: 'Beta' }, { name: 'Gamma' }])).toBe(
            'Used by Alpha, Beta and Gamma: a change here updates all of them.',
        );
    });

    it('lists three other companies with commas', () => {
        expect(sharedDetailsText('Beta', [{ name: 'Alpha' }, { name: 'Gamma' }, { name: 'Delta' }])).toBe(
            'Used by Beta, Alpha, Gamma and Delta: a change here updates all of them.',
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
