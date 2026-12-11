import { describe, expect, test } from 'vite-plus/test';

import { productLabel, productOption } from './product-label';

describe('productLabel', () => {
    test('puts the SKU in brackets before the name', () => {
        expect(productLabel('Hex bolt M8', 'P2600012')).toBe('[P2600012] Hex bolt M8');
    });

    test('shows the name alone without a SKU', () => {
        expect(productLabel('Hex bolt M8', '')).toBe('Hex bolt M8');
        expect(productLabel('Hex bolt M8', '  ')).toBe('Hex bolt M8');
        expect(productLabel('Hex bolt M8', null)).toBe('Hex bolt M8');
        expect(productLabel('Hex bolt M8')).toBe('Hex bolt M8');
    });
});

describe('productOption', () => {
    test('folds the SKU line into the label', () => {
        expect(productOption({ value: 7, label: 'Hex bolt M8', description: 'P2600012' })).toEqual({
            value: 7,
            label: '[P2600012] Hex bolt M8',
        });
    });
});
