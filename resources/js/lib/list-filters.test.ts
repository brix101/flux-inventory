import { describe, expect, it } from 'vite-plus/test';

import { chipValue, clearFilter, isFilterActive, isFilterOffered, productRecordFilter } from './list-filters';
import type { FilterDefinition } from '@/types/list';

const bolt = { value: '12', label: '[BOLT-M8] Hex bolt M8' };

describe('productRecordFilter', () => {
    it('searches the shared catalog, archived products included, for people who may view products', () => {
        expect(productRecordFilter('alpha', null, true)).toEqual([
            {
                type: 'record',
                key: 'product',
                label: 'Product',
                searchUrl: '/alpha/products/search?archived=1',
                selected: null,
            },
        ]);
    });

    it('keeps the chip of a product in the URL without offering the picker', () => {
        const [filter] = productRecordFilter('alpha', bolt, false);
        expect(filter).toEqual({ type: 'record', key: 'product', label: 'Product', selected: bolt });
        expect(isFilterOffered(filter)).toBe(false);
    });

    it('is left out for people who may not view products when the URL has no product', () => {
        expect(productRecordFilter('alpha', null, false)).toEqual([]);
    });
});

describe('a record filter chip', () => {
    const [filter] = productRecordFilter('alpha', bolt, true);

    it('is named by the server', () => {
        expect(isFilterActive(filter, { product: 12 })).toBe(true);
        expect(chipValue(filter, { product: 12 })).toBe('[BOLT-M8] Hex bolt M8');
        expect(chipValue(filter, { product: '12' })).toBe('[BOLT-M8] Hex bolt M8');
    });

    it('shows #id for a value the server did not name', () => {
        expect(chipValue(filter, { product: 99 })).toBe('#99');
    });

    it('is cleared by removing its key', () => {
        expect(clearFilter(filter)).toEqual({ product: null });
        expect(isFilterActive(filter, { product: null })).toBe(false);
        expect(isFilterActive(filter, {})).toBe(false);
    });

    it('is offered under + Filter when the user may search', () => {
        expect(isFilterOffered(filter)).toBe(true);
    });
});

describe('other filters', () => {
    it('name a select by its option and a date range by its ends', () => {
        const kind: FilterDefinition = {
            type: 'select',
            key: 'kind',
            label: 'Kind',
            options: [{ value: 'receipt', label: 'Receipt' }],
        };
        const date: FilterDefinition = { type: 'date-range', key: 'date', label: 'Date', fromKey: 'from', toKey: 'to' };
        expect(chipValue(kind, { kind: 'receipt' })).toBe('Receipt');
        expect(chipValue(date, { from: '2026-12-01', to: '2026-12-31' })).toBe('2026-12-01 – 2026-12-31');
        expect(chipValue(date, { to: '2026-12-31' })).toBe('until 2026-12-31');
        expect(clearFilter(date)).toEqual({ from: null, to: null });
        expect(isFilterOffered(kind) && isFilterOffered(date)).toBe(true);
    });
});
