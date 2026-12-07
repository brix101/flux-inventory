import { describe, expect, it } from 'vite-plus/test';

import { recordSearchUrl, withChosenOption } from './record-search';

describe('recordSearchUrl', () => {
    it('encodes the term', () => {
        expect(recordSearchUrl('/alpha/products/search', 'hex bolt & nut 50%')).toBe(
            '/alpha/products/search?q=hex%20bolt%20%26%20nut%2050%25',
        );
        expect(recordSearchUrl('/alpha/products/search', 'a/b?c=d#e')).toBe(
            '/alpha/products/search?q=a%2Fb%3Fc%3Dd%23e',
        );
    });

    it('sends an empty q for an empty or blank term', () => {
        expect(recordSearchUrl('/alpha/products/search', '')).toBe('/alpha/products/search?q=');
        expect(recordSearchUrl('/alpha/products/search', '   ')).toBe('/alpha/products/search?q=');
    });

    it('adds to a query string the URL already has', () => {
        expect(recordSearchUrl('/alpha/contacts/search?kind=supplier', 'acme')).toBe(
            '/alpha/contacts/search?kind=supplier&q=acme',
        );
    });
});

describe('withChosenOption', () => {
    const bolt = { value: 1, label: 'Hex bolt M8', description: 'HB-M8' };
    const nut = { value: 2, label: 'Hex nut M8', description: 'HN-M8' };
    const washer = { value: 3, label: 'Washer M8', description: 'WS-M8' };

    it('keeps the chosen record when the results leave it out', () => {
        expect(withChosenOption([nut, washer], bolt)).toEqual([nut, washer, bolt]);
        expect(withChosenOption([], bolt)).toEqual([bolt]);
    });

    it("keeps the server's order and adds nothing when the chosen record is among the results", () => {
        expect(withChosenOption([washer, bolt, nut], bolt)).toEqual([washer, bolt, nut]);
        expect(withChosenOption([washer, { ...bolt, label: 'Hex bolt M8 (renamed)' }], bolt)).toEqual([
            washer,
            { ...bolt, label: 'Hex bolt M8 (renamed)' },
        ]);
    });

    it('returns the results as they are when nothing is chosen', () => {
        expect(withChosenOption([nut], null)).toEqual([nut]);
        expect(withChosenOption([nut], undefined)).toEqual([nut]);
    });
});
