import { describe, expect, it } from 'vite-plus/test';

import {
    chipValue,
    clearFilter,
    filterKeys,
    isFilterActive,
    isFilterOffered,
    productRecordFilter,
} from './list-filters';

const bolt = { value: '12', label: '[BOLT-M8] Hex bolt M8' };

describe('record filter edges', () => {
    it('names a value the server sent no label for by id, never a bare number', () => {
        const [filter] = productRecordFilter('alpha', null, true);
        expect(chipValue(filter, { product: 7 })).toBe('#7');
        expect(chipValue(filter, { product: '-5' })).toBe('#-5');
    });

    it('does not reuse the label of another product than the one in the URL', () => {
        const [filter] = productRecordFilter('alpha', bolt, true);
        expect(chipValue(filter, { product: 120 })).toBe('#120');
        expect(chipValue(filter, { product: '012' })).toBe('#012');
    });

    it('is active only with a value, and 0 counts as one', () => {
        const [filter] = productRecordFilter('alpha', bolt, true);
        expect(isFilterActive(filter, { product: '' })).toBe(false);
        expect(isFilterActive(filter, { product: undefined })).toBe(false);
        expect(isFilterActive(filter, { product: 0 })).toBe(true);
    });

    it('clears only its own key, also when not offered', () => {
        const [filter] = productRecordFilter('beta', bolt, false);
        expect(filterKeys(filter)).toEqual(['product']);
        expect(clearFilter(filter)).toEqual({ product: null });
        expect(isFilterOffered(filter)).toBe(false);
    });

    it('searches the current company, archived included', () => {
        const [filter] = productRecordFilter('beta', null, true);
        expect(filter.type === 'record' && filter.searchUrl).toBe('/beta/products/search?archived=1');
    });
});
