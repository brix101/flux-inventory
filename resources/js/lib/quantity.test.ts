import { describe, expect, it } from 'vite-plus/test';

import { formatQuantity } from './quantity';

describe('formatQuantity', () => {
    it('drops trailing zeros and adds thousands separators', () => {
        expect(formatQuantity('1234.500')).toBe('1,234.5');
        expect(formatQuantity('10.000')).toBe('10');
        expect(formatQuantity('0.125')).toBe('0.125');
    });

    it('shows zero as 0', () => {
        expect(formatQuantity('0.000')).toBe('0');
    });

    it('keeps large values exact', () => {
        expect(formatQuantity('99999999999.999')).toBe('99,999,999,999.999');
    });

    it('shows anything that is not a decimal unchanged', () => {
        expect(formatQuantity('')).toBe('');
        expect(formatQuantity('abc')).toBe('abc');
        expect(formatQuantity('1e3')).toBe('1e3');
    });
});
