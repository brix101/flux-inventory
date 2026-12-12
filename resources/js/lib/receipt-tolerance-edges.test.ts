import { describe, expect, it } from 'vite-plus/test';

import { acceptsDecimal, padDecimal } from '../components/fields/decimal';
import { checkTolerance, TOLERANCE_MESSAGE } from './receipt-tolerance';

describe('checkTolerance edges', () => {
    it.each(['002.50', '2.', '.5', ' 2 ', '100.00', '100.', '099.99', '0.01', '0.', '00000000000100.00', '\t3\n'])(
        'accepts %j',
        (text) => {
            expect(checkTolerance(text)).toBeNull();
        },
    );

    it.each([
        '2,5',
        '100.001',
        '0.001',
        '2.000',
        '100.10',
        '100.01',
        '-0',
        '1 0',
        '1e1',
        'NaN',
        'Infinity',
        String.fromCodePoint(0x0662),
        String.fromCodePoint(0xff12),
        `2${String.fromCodePoint(0)}`,
        `${String.fromCodePoint(0)}2`,
        '9'.repeat(10_000),
        `1${'0'.repeat(1_000)}`,
        `0.${'0'.repeat(1_000)}1`,
        '2%',
    ])('refuses %j', (text) => {
        expect(checkTolerance(text)).toBe(TOLERANCE_MESSAGE);
    });

    it('agrees with the 0 to 100 range for every value the field lets through, padded or not', () => {
        const wrong: string[] = [];
        for (let centavos = 0; centavos <= 100_100; centavos += 37) {
            const whole = Math.floor(centavos / 100);
            const fraction = String(centavos % 100).padStart(2, '0');
            for (const text of [
                `${whole}.${fraction}`,
                `${whole}.${fraction[0]}`,
                `${whole}`,
                `0${whole}.${fraction}`,
            ]) {
                if (!acceptsDecimal(text, 2)) continue;
                const value = Number(text);
                const expected = value <= 100 ? null : TOLERANCE_MESSAGE;
                if (checkTolerance(text) !== expected) wrong.push(text);
                if (checkTolerance(padDecimal(text, 2)) !== expected) wrong.push(`${text} padded`);
            }
        }
        expect(wrong).toEqual([]);
    });

    it('the field never lets through what the check would need to refuse for its form', () => {
        for (const text of ['+2', '-1', '2,5', '1e2', '2.001', ' 2']) {
            expect(acceptsDecimal(text, 2), text).toBe(false);
        }
        expect(padDecimal('2.', 2)).toBe('2.00');
        expect(padDecimal('.5', 2)).toBe('0.50');
        expect(padDecimal('002.5', 2)).toBe('2.50');
    });
});
