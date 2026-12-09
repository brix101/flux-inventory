import { describe, expect, it } from 'vite-plus/test';

import { paletteFilter, parseRecordValue, recordHref, recordValue } from './command-palette';

describe('recordValue and parseRecordValue', () => {
    it('round-trips products and contacts', () => {
        expect(recordValue('product', 7)).toBe('product:7');
        expect(recordValue('contact', 12)).toBe('contact:12');
        expect(parseRecordValue('product:7')).toEqual({ kind: 'product', id: 7 });
        expect(parseRecordValue('contact:12')).toEqual({ kind: 'contact', id: 12 });
    });

    it('is null for pages, companies and malformed ids', () => {
        expect(parseRecordValue('Contacts Contacts')).toBeNull();
        expect(parseRecordValue('Switch to Beta beta')).toBeNull();
        expect(parseRecordValue('contact:')).toBeNull();
        expect(parseRecordValue('contact:abc')).toBeNull();
        expect(parseRecordValue('contact:-1')).toBeNull();
        expect(parseRecordValue('contact:1.5')).toBeNull();
    });
});

describe('recordHref', () => {
    it('opens the record page in the company', () => {
        expect(recordHref('alpha', 'contact', 12)).toBe('/alpha/contacts/12');
        expect(recordHref('beta', 'product', 7)).toBe('/beta/products/7');
    });
});

describe('paletteFilter', () => {
    it('scores every found record the same, whatever the term', () => {
        expect(paletteFilter('contact:12', '123456789000')).toBe(1);
        expect(paletteFilter('product:7', 'zzz')).toBe(1);
    });

    it('matches pages as cmdk does', () => {
        expect(paletteFilter('Inventory Products', 'prod')).toBeGreaterThan(0);
        expect(paletteFilter('Inventory Products', 'zzz')).toBe(0);
    });
});

describe('parseRecordValue at the edges', () => {
    it('ignores other prefixes and other cases', () => {
        expect(parseRecordValue('contacts:12')).toBeNull();
        expect(parseRecordValue('Contact:12')).toBeNull();
        expect(parseRecordValue('customer:12')).toBeNull();
        expect(parseRecordValue('supplier:12')).toBeNull();
        expect(parseRecordValue('products:7')).toBeNull();
        expect(parseRecordValue(':12')).toBeNull();
        expect(parseRecordValue('12')).toBeNull();
        expect(parseRecordValue('')).toBeNull();
    });

    it('refuses zero, huge and non-numeric ids', () => {
        expect(parseRecordValue('contact:0')).toBeNull();
        expect(parseRecordValue('product:0')).toBeNull();
        expect(parseRecordValue('contact:9007199254740993')).toBeNull();
        expect(parseRecordValue('contact:NaN')).toBeNull();
        expect(parseRecordValue('contact:Infinity')).toBeNull();
        expect(parseRecordValue('product:7:8')).toBeNull();
    });

    it('takes digits only: no hex, exponents, signs, spaces or decimals', () => {
        for (const id of ['0x10', '0b1', '0o7', '1e3', '+12', ' 12', '12 ', '\t12', '12.0', '1_000', '١٢']) {
            expect(parseRecordValue(`contact:${id}`)).toBeNull();
            expect(parseRecordValue(`product:${id}`)).toBeNull();
        }
        expect(parseRecordValue('contact:012')).toEqual({ kind: 'contact', id: 12 });
    });

    it('round-trips the largest safe id', () => {
        const id = Number.MAX_SAFE_INTEGER;
        expect(parseRecordValue(recordValue('contact', id))).toEqual({ kind: 'contact', id });
    });

    it('never reads a page or company item as a record', () => {
        // Page items are "<app> <title>", company items "Switch to <name> <code>".
        expect(parseRecordValue('Contacts Contacts')).toBeNull();
        expect(parseRecordValue('Switch to contact:12 Co beta')).toBeNull();
    });
});

describe('paletteFilter at the edges', () => {
    it('keeps found records even with an empty search or keywords', () => {
        expect(paletteFilter('contact:12', '')).toBe(1);
        expect(paletteFilter('contact:12', 'x', ['nothing'])).toBe(1);
    });

    it('filters a malformed record value like any other item', () => {
        expect(paletteFilter('contact:abc', 'zzz')).toBe(0);
    });

    it('matches page keywords as cmdk does', () => {
        expect(paletteFilter('Contacts Contacts', 'cont')).toBeGreaterThan(0);
        expect(paletteFilter('Switch to Beta beta', 'beta')).toBeGreaterThan(0);
    });
});
