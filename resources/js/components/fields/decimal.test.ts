import { describe, expect, it } from 'vite-plus/test';

import { acceptsDecimal, padDecimal } from './decimal';

describe('acceptsDecimal', () => {
    it('takes 2 decimals for amounts and refuses a third', () => {
        expect(acceptsDecimal('1.23', 2)).toBe(true);
        expect(acceptsDecimal('1.234', 2)).toBe(false);
    });

    it('takes 4 decimals for prices', () => {
        expect(acceptsDecimal('1.2345', 4)).toBe(true);
        expect(acceptsDecimal('1.23456', 4)).toBe(false);
    });

    it('takes 3 decimals for quantities', () => {
        expect(acceptsDecimal('2.125', 3)).toBe(true);
        expect(acceptsDecimal('2.1255', 3)).toBe(false);
    });

    it('refuses letters, signs, separators and a second dot', () => {
        for (const text of ['1a', 'abc', '1e3', '-1', '+1', '1,000', '1.2.3', '1..', ' 1']) {
            expect(acceptsDecimal(text, 2), text).toBe(false);
        }
    });

    it('allows what a user types on the way to a number', () => {
        for (const text of ['', '.', '0.', '12.', '.5']) {
            expect(acceptsDecimal(text, 2), text).toBe(true);
        }
    });

    it('takes whole numbers only for scale 0, without a dot', () => {
        for (const text of ['', '0', '30', '365']) {
            expect(acceptsDecimal(text, 0), text).toBe(true);
        }
        for (const text of ['30.', '.', '.5', '3.0', '-1', '1e3']) {
            expect(acceptsDecimal(text, 0), text).toBe(false);
        }
    });

    it('refuses more whole digits than the column holds', () => {
        expect(acceptsDecimal('999999999999', 2)).toBe(true);
        expect(acceptsDecimal('9999999999999', 2)).toBe(false);
        expect(acceptsDecimal('9999999999', 4)).toBe(true);
        expect(acceptsDecimal('99999999999', 4)).toBe(false);
    });
});

describe('padDecimal', () => {
    it('pads to the scale', () => {
        expect(padDecimal('12.5', 2)).toBe('12.50');
        expect(padDecimal('12', 2)).toBe('12.00');
        expect(padDecimal('12.', 4)).toBe('12.0000');
        expect(padDecimal('7.1', 3)).toBe('7.100');
    });

    it('adds a leading zero and drops extra ones', () => {
        expect(padDecimal('.5', 2)).toBe('0.50');
        expect(padDecimal('007.5', 2)).toBe('7.50');
        expect(padDecimal('0', 2)).toBe('0.00');
    });

    it('keeps an empty value empty', () => {
        expect(padDecimal('', 2)).toBe('');
        expect(padDecimal('.', 2)).toBe('');
    });

    it('never rounds through a JS number', () => {
        expect(padDecimal('999999999999.9', 2)).toBe('999999999999.90');
        expect(padDecimal('0.1', 2)).toBe('0.10');
    });

    it('leaves text it cannot read alone', () => {
        expect(padDecimal('abc', 2)).toBe('abc');
    });
});

describe('decimal field edge cases (tester)', () => {
    it('refuses whitespace anywhere', () => {
        for (const text of ['1 ', ' ', '1 .5', '\t1']) {
            expect(acceptsDecimal(text, 2), JSON.stringify(text)).toBe(false);
        }
    });

    it('refuses non-ASCII digits and full-width dots', () => {
        for (const text of ['١٢', '１２', '1．5']) {
            expect(acceptsDecimal(text, 2), text).toBe(false);
        }
    });

    it('refuses any decimals beyond the scale for each field kind', () => {
        expect(acceptsDecimal('.123', 2)).toBe(false);
        expect(acceptsDecimal('.12345', 4)).toBe(false);
        expect(acceptsDecimal('.1234', 3)).toBe(false);
    });

    it('takes leading zeros, which the pad then drops', () => {
        expect(acceptsDecimal('000.5', 2)).toBe(true);
        expect(padDecimal('000.5', 2)).toBe('0.50');
        expect(padDecimal('00', 3)).toBe('0.000');
    });

    it('pads the largest values of each column exactly', () => {
        expect(padDecimal('99999999999.9', 3)).toBe('99999999999.900');
        expect(padDecimal('9999999999.1', 4)).toBe('9999999999.1000');
    });

    it('keeps a padded value unchanged on a second blur', () => {
        expect(padDecimal(padDecimal('12.5', 2), 2)).toBe('12.50');
    });
});
