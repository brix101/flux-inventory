import { describe, expect, it } from 'vite-plus/test';

import { currencySymbol, formatMoney, sameAmount } from './money';

describe('formatMoney', () => {
    it('formats an amount string in the currency', () => {
        expect(formatMoney('1234.5', 'PHP')).toBe('₱1,234.50');
        expect(formatMoney('0', 'USD')).toBe('$0.00');
    });

    it('keeps large amounts exact', () => {
        expect(formatMoney('999999999999.99', 'PHP')).toBe('₱999,999,999,999.99');
        expect(formatMoney('9007199254740993.01', 'PHP')).toBe('₱9,007,199,254,740,993.01');
    });

    it('formats negative amounts', () => {
        expect(formatMoney('-12.30', 'PHP')).toBe('-₱12.30');
    });

    it('returns text that is not an amount as it is', () => {
        expect(formatMoney('', 'PHP')).toBe('');
        expect(formatMoney('abc', 'PHP')).toBe('abc');
        expect(formatMoney('1e3', 'PHP')).toBe('1e3');
    });
});

describe('currencySymbol', () => {
    it('gives the narrow symbol of the currency', () => {
        expect(currencySymbol('PHP')).toBe('₱');
        expect(currencySymbol('USD')).toBe('$');
    });
});

describe('formatMoney edge cases (tester)', () => {
    it('rounds half up on the decimal string, not through a float', () => {
        // As a JS number 1.005 is 1.00499…, which would show ₱1.00.
        expect(formatMoney('1.005', 'PHP')).toBe('₱1.01');
        expect(formatMoney('2.675', 'PHP')).toBe('₱2.68');
        expect(formatMoney('0.125', 'PHP')).toBe('₱0.13');
    });

    it('formats 4-decimal prices from the server to centavos', () => {
        expect(formatMoney('12.3450', 'PHP')).toBe('₱12.35');
    });

    it('drops leading zeros', () => {
        expect(formatMoney('007.50', 'PHP')).toBe('₱7.50');
    });

    it('formats the largest NUMERIC(14,2) amount exactly', () => {
        expect(formatMoney('-999999999999.99', 'PHP')).toBe('-₱999,999,999,999.99');
    });

    it('uses each currency own symbol and decimals', () => {
        expect(formatMoney('1234.5', 'EUR')).toBe('€1,234.50');
        expect(formatMoney('1234.5', 'JPY')).toBe('¥1,235');
    });

    it('leaves half-typed or padded text as it is', () => {
        for (const text of ['.5', '1.', ' 1', '1 ', '1,000', '+1', 'NaN', 'Infinity']) {
            expect(formatMoney(text, 'PHP'), text).toBe(text);
        }
    });
});

describe('formatMoney scale', () => {
    it('shows unit prices and costs with 2 decimals, and up to 4 only when they have them', () => {
        expect(formatMoney('395.0000', 'PHP', 4)).toBe('₱395.00');
        expect(formatMoney('60.7500', 'PHP', 4)).toBe('₱60.75');
        expect(formatMoney('60.7550', 'PHP', 4)).toBe('₱60.755');
        expect(formatMoney('0.1235', 'PHP', 4)).toBe('₱0.1235');
        expect(formatMoney('12.3456', 'PHP', 4)).toBe('₱12.3456');
        expect(formatMoney('12.5', 'PHP', 4)).toBe('₱12.50');
        expect(formatMoney('-60.7500', 'PHP', 4)).toBe('-₱60.75');
        expect(formatMoney('-0.1235', 'PHP', 4)).toBe('-₱0.1235');
        expect(formatMoney('0', 'PHP', 4)).toBe('₱0.00');
        expect(formatMoney('0.0000', 'PHP', 4)).toBe('₱0.00');
        expect(formatMoney('99999999999999.9999', 'PHP', 4)).toBe('₱99,999,999,999,999.9999');
    });

    it("never goes below the currency's own decimals, nor rounds a price away", () => {
        expect(formatMoney('1234.5000', 'JPY', 4)).toBe('¥1,234.5');
        expect(formatMoney('1234.0000', 'JPY', 4)).toBe('¥1,234');
    });

    it("keeps the currency's own decimals by default", () => {
        expect(formatMoney('12.3456', 'PHP')).toBe('₱12.35');
        expect(formatMoney('12.3456', 'PHP', 2)).toBe('₱12.35');
    });
});

describe('unknown currency codes', () => {
    it('shows the code instead of failing', () => {
        // Intl's own output for a well-formed code it doesn't know, with a no-break space.
        expect(formatMoney('12', 'XYZ')).toBe('XYZ\u00a012.00');
        expect(formatMoney('1234.5', 'PHPX')).toBe('PHPX 1,234.50');
        expect(formatMoney('12', 'PHPX', 4)).toBe('PHPX 12.00');
        expect(formatMoney('12.3450', 'PHPX', 4)).toBe('PHPX 12.345');
        expect(formatMoney('12', '')).toBe('12.00');
    });

    it('gives the code as the symbol instead of failing', () => {
        expect(currencySymbol('PHPX')).toBe('PHPX');
        expect(currencySymbol('XYZ')).toBe('XYZ');
        expect(currencySymbol('')).toBe('');
    });
});

describe('sameAmount', () => {
    it('compares amounts whatever their scale', () => {
        expect(sameAmount('12.5', '12.5000')).toBe(true);
        expect(sameAmount('12', '12.00')).toBe(true);
        expect(sameAmount('012.50', '12.5')).toBe(true);
        expect(sameAmount('0', '0.0000')).toBe(true);
        expect(sameAmount('-0.00', '0')).toBe(true);
    });

    it('tells different amounts apart', () => {
        expect(sameAmount('12.5', '12.51')).toBe(false);
        expect(sameAmount('125', '12.5')).toBe(false);
        expect(sameAmount('-1', '1')).toBe(false);
    });

    it('treats blank as no amount', () => {
        expect(sameAmount('', '')).toBe(true);
        expect(sameAmount(' ', '')).toBe(true);
        expect(sameAmount('', '0')).toBe(false);
    });
});
