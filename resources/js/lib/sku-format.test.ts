import { describe, expect, it } from 'vite-plus/test';

import {
    checkDigits,
    checkNextNumber,
    checkPrefixPattern,
    fieldHint,
    fillPrefix,
    formatNumber,
    previewNumber,
    sameSeries,
    wholeNumber,
} from './sku-format';

describe('fillPrefix', () => {
    it('fills the year, two-digit year and month from the given date', () => {
        expect(fillPrefix('ALPHA-{year}-', '2026-03-05')).toBe('ALPHA-2026-');
        expect(fillPrefix('P{yy}', '2026-03-05')).toBe('P26');
        expect(fillPrefix('P{yy}{month}', '2026-03-05')).toBe('P2603');
        expect(fillPrefix('{year}/{month}/', '2027-12-01')).toBe('2027/12/');
    });

    it('pads a year ending in 0x and fills every occurrence', () => {
        expect(fillPrefix('P{yy}', '2105-01-01')).toBe('P05');
        expect(fillPrefix('{yy}-{yy}-', '2026-01-01')).toBe('26-26-');
    });

    it('leaves a pattern without placeholders as it is', () => {
        expect(fillPrefix('ALP-', '2026-03-05')).toBe('ALP-');
    });
});

describe('formatNumber and previewNumber', () => {
    it('pads the number to the digits', () => {
        expect(formatNumber('P26', 42, 5)).toBe('P2600042');
        expect(previewNumber('P{yy}', '2026-06-01', 42, 5)).toBe('P2600042');
    });

    it('lets the number outgrow its digits', () => {
        expect(formatNumber('ALP-26-', 1000, 3)).toBe('ALP-26-1000');
        expect(previewNumber('ALP-{yy}-', '2026-06-01', 1, 3)).toBe('ALP-26-001');
    });

    it('previews a document row with the same helpers', () => {
        expect(previewNumber('PO/{yy}/', '2026-06-01', 12, 4)).toBe('PO/26/0012');
    });
});

describe('sameSeries', () => {
    it('compares the filled-in prefixes, ignoring case', () => {
        expect(sameSeries('P{yy}', 'P{yy}', '2026-06-01')).toBe(true);
        expect(sameSeries('ALP-{yy}-', 'ALP-26-', '2026-06-01')).toBe(true);
        expect(sameSeries('ALP-{yy}-', 'ALP-{year}-', '2026-06-01')).toBe(false);
    });
});

describe('checkPrefixPattern', () => {
    it('allows capitals, digits, separators and placeholders', () => {
        for (const pattern of ['ALP{year}', 'P{yy}{month}', 'ALP-', 'P{yy}', 'A.B/C_D-', 'ABCDEFGHIJKLMN{year}']) {
            expect(checkPrefixPattern(pattern), pattern).toBeNull();
        }
    });

    it('refuses an empty or too long pattern', () => {
        expect(checkPrefixPattern('')).toBe('Enter a prefix.');
        expect(checkPrefixPattern('ABCDEFGHIJKLMNOPQRSTU')).toBe('Use at most 20 characters.');
    });

    it('refuses other characters and unknown placeholders', () => {
        const message = 'Use capital letters, digits, - / . _ and {year}, {yy}, {month}.';
        for (const pattern of ['alp-', '{date}-', 'A B', 'ALP-{YEAR}', 'Ñ-', '{year']) {
            expect(checkPrefixPattern(pattern), pattern).toBe(message);
        }
    });

    it('refuses a pattern ending in a typed digit', () => {
        const message = 'End the prefix with a capital letter, one of - / . _ or {year}, {yy}, {month}, not a digit.';
        expect(checkPrefixPattern('ALP1')).toBe(message);
        expect(checkPrefixPattern('P{year}1')).toBe(message);
        expect(checkPrefixPattern('20{yy}')).toBeNull();
    });

    it('needs a year with the month', () => {
        expect(checkPrefixPattern('{month}-')).toBe('Use {month} together with {year} or {yy}.');
        expect(checkPrefixPattern('ALP-{month}')).toBe('Use {month} together with {year} or {yy}.');
    });
});

describe('checkDigits and checkNextNumber', () => {
    it('accepts 1 to 10 digits', () => {
        expect(checkDigits(1)).toBeNull();
        expect(checkDigits(10)).toBeNull();
        expect(checkDigits(0)).toBe('Pick from 1 to 10 digits.');
        expect(checkDigits(11)).toBe('Pick from 1 to 10 digits.');
        expect(checkDigits(2.5)).toBe('Pick from 1 to 10 digits.');
    });

    it('accepts next numbers from 1 to 999,999,999', () => {
        expect(checkNextNumber(1)).toBeNull();
        expect(checkNextNumber(999_999_999)).toBeNull();
        expect(checkNextNumber(0)).toBe('Pick a number from 1 to 999,999,999.');
        expect(checkNextNumber(1_000_000_000)).toBe('Pick a number from 1 to 999,999,999.');
        expect(checkNextNumber(Number.NaN)).toBe('Pick a number from 1 to 999,999,999.');
    });
});

describe('wholeNumber', () => {
    it('reads whole numbers as typed, spaces allowed', () => {
        expect(wholeNumber('42')).toBe(42);
        expect(wholeNumber(' 007 ')).toBe(7);
    });

    it('gives NaN for anything else', () => {
        for (const value of ['', ' ', '4.2', '-1', '1e3', 'abc', '12a']) {
            expect(wholeNumber(value), value).toBeNaN();
        }
    });
});

describe('fieldHint', () => {
    const check = () => 'Pick from 1 to 10 digits.';

    it("prefers the server's message", () => {
        expect(fieldHint('P2600120 already exists.', true, check)).toBe('P2600120 already exists.');
        expect(fieldHint('P2600120 already exists.', false, check)).toBe('P2600120 already exists.');
    });

    it('runs the instant check only on a changed field', () => {
        expect(fieldHint(undefined, true, check)).toBe('Pick from 1 to 10 digits.');
        expect(fieldHint(undefined, false, check)).toBeNull();
        expect(fieldHint(undefined, true, () => null)).toBeNull();
    });
});
