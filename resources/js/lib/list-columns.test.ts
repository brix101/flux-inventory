import { describe, expect, it } from 'vite-plus/test';

import {
    browserStorage,
    hasOfferedChanges,
    hideableColumns,
    linkColumnKey,
    listColumnsKey,
    parseColumnChanges,
    readColumnChanges,
    shownColumns,
    storeColumnChanges,
    withColumnChange,
    withoutOfferedChanges,
    type ChoosableColumn,
    type ColumnStorage,
} from './list-columns';

function fakeStorage(initial: Record<string, string> = {}): ColumnStorage & { items: Map<string, string> } {
    const items = new Map(Object.entries(initial));
    return {
        items,
        getItem: (key) => items.get(key) ?? null,
        setItem: (key, value) => void items.set(key, value),
        removeItem: (key) => void items.delete(key),
    };
}

const blockedStorage: ColumnStorage = {
    getItem: () => {
        throw new Error('SecurityError');
    },
    setItem: () => {
        throw new Error('QuotaExceededError');
    },
    removeItem: () => {
        throw new Error('SecurityError');
    },
};

const columns: ChoosableColumn[] = [
    { key: 'name', label: 'Name' },
    { key: 'sku', label: 'SKU' },
    { key: 'category', label: 'Category' },
    { key: 'barcode', label: 'Barcode', hiddenByDefault: true },
    { key: 'status', label: 'Status', fixed: true },
    { key: 'actions', label: '' },
];

const keys = (list: ChoosableColumn[]) => list.map((column) => column.key);

describe('shownColumns', () => {
    it('shows the defaults without stored changes', () => {
        expect(keys(shownColumns(columns, {}))).toEqual(['name', 'sku', 'category', 'status', 'actions']);
    });

    it('applies the stored changes on top of the defaults', () => {
        expect(keys(shownColumns(columns, { sku: false, barcode: true }))).toEqual([
            'name',
            'category',
            'barcode',
            'status',
            'actions',
        ]);
    });

    it('always shows the link, unlabelled and fixed columns', () => {
        expect(keys(shownColumns(columns, { name: false, status: false, actions: false }))).toEqual([
            'name',
            'sku',
            'category',
            'status',
            'actions',
        ]);
    });

    it('ignores a stored key for a column the page did not receive', () => {
        expect(keys(shownColumns(columns, { cost: true }))).toEqual(keys(shownColumns(columns, {})));
    });

    it('shows a column added later with its default', () => {
        const stored = { sku: false };
        const later = [
            ...columns,
            { key: 'owner', label: 'Owner' },
            { key: 'cost', label: 'Cost', hiddenByDefault: true },
        ];
        expect(keys(shownColumns(later, stored))).toContain('owner');
        expect(keys(shownColumns(later, stored))).not.toContain('cost');
    });

    it('lets a column marked link replace the first', () => {
        const products: ChoosableColumn[] = [
            { key: 'image', label: 'Image' },
            { key: 'name', label: 'Name', link: true },
        ];
        expect(linkColumnKey(products)).toBe('name');
        expect(keys(shownColumns(products, { image: false, name: false }))).toEqual(['name']);
    });
});

describe('hideableColumns', () => {
    it('offers every column but the link, unlabelled and fixed ones, in table order', () => {
        expect(keys(hideableColumns(columns))).toEqual(['sku', 'category', 'barcode']);
    });

    it('offers the first column when another one holds the link', () => {
        expect(
            keys(
                hideableColumns([
                    { key: 'image', label: 'Image' },
                    { key: 'name', label: 'Name', link: true },
                ]),
            ),
        ).toEqual(['image']);
    });

    it('offers nothing when no column can be hidden', () => {
        expect(
            hideableColumns([
                { key: 'name', label: 'Name' },
                { key: 'actions', label: '' },
            ]),
        ).toEqual([]);
        expect(hideableColumns([])).toEqual([]);
    });
});

describe('withColumnChange', () => {
    it('stores a change from the default', () => {
        expect(withColumnChange(columns, {}, 'sku', false)).toEqual({ sku: false });
        expect(withColumnChange(columns, {}, 'barcode', true)).toEqual({ barcode: true });
    });

    it('drops a choice equal to the default', () => {
        expect(withColumnChange(columns, { sku: false }, 'sku', true)).toEqual({});
        expect(withColumnChange(columns, { barcode: true }, 'barcode', false)).toEqual({});
    });

    it('keeps changes for columns this page did not receive', () => {
        expect(withColumnChange(columns, { cost: true }, 'sku', false)).toEqual({ cost: true, sku: false });
    });
});

describe('reset to default', () => {
    // Average cost was shown in Alpha (products:edit); this page (Beta, without it) never received it.
    const elsewhere = { cost: true };

    it('has nothing to reset when only columns this page did not receive are changed', () => {
        expect(hasOfferedChanges(columns, {})).toBe(false);
        expect(hasOfferedChanges(columns, elsewhere)).toBe(false);
    });

    it('has nothing to reset when a stored change equals the default', () => {
        expect(hasOfferedChanges(columns, { sku: true, barcode: false })).toBe(false);
    });

    it('has something to reset when an offered column differs from its default', () => {
        expect(hasOfferedChanges(columns, { ...elsewhere, sku: false })).toBe(true);
        expect(hasOfferedChanges(columns, { barcode: true })).toBe(true);
    });

    it('ignores changes to columns that are never offered', () => {
        expect(hasOfferedChanges(columns, { name: false, status: false, actions: false })).toBe(false);
    });

    it('clears the offered columns and keeps the changes for columns this page did not receive', () => {
        expect(withoutOfferedChanges(columns, { ...elsewhere, sku: false, barcode: true })).toEqual(elsewhere);
        expect(withoutOfferedChanges(columns, { sku: false })).toEqual({});
    });

    it('removes the storage key when nothing is left, and keeps the other changes otherwise', () => {
        const key = listColumnsKey(1, 'products');
        const storage = fakeStorage();
        storeColumnChanges(storage, key, withoutOfferedChanges(columns, { sku: false }));
        expect(storage.items.has(key)).toBe(false);
        storeColumnChanges(storage, key, withoutOfferedChanges(columns, { ...elsewhere, sku: false }));
        expect(storage.items.get(key)).toBe('{"cost":true}');
    });
});

describe('parseColumnChanges', () => {
    it('reads stored changes', () => {
        expect(parseColumnChanges('{"sku":false,"barcode":true}')).toEqual({ sku: false, barcode: true });
    });

    it('falls back to the defaults on broken or unexpected JSON', () => {
        expect(parseColumnChanges(null)).toEqual({});
        expect(parseColumnChanges('{sku:')).toEqual({});
        expect(parseColumnChanges('null')).toEqual({});
        expect(parseColumnChanges('[false]')).toEqual({});
        expect(parseColumnChanges('"sku"')).toEqual({});
        expect(parseColumnChanges('{"sku":"no","category":false}')).toEqual({ category: false });
    });
});

describe('storage', () => {
    it('keys the choice by user id and list name', () => {
        expect(listColumnsKey(7, 'stock-moves')).toBe('list-columns:7:stock-moves');
    });

    it('stores only the changes and reads them back', () => {
        const storage = fakeStorage();
        const key = listColumnsKey(1, 'products');
        storeColumnChanges(storage, key, { sku: false });
        expect(storage.items.get(key)).toBe('{"sku":false}');
        expect(readColumnChanges(storage, key)).toEqual({ sku: false });
        expect(readColumnChanges(storage, listColumnsKey(2, 'products'))).toEqual({});
    });

    it('removes the key on reset', () => {
        const key = listColumnsKey(1, 'products');
        const storage = fakeStorage({ [key]: '{"sku":false}' });
        storeColumnChanges(storage, key, {});
        expect(storage.items.has(key)).toBe(false);
    });

    it('falls back to the defaults when storage is broken or blocked', () => {
        const key = listColumnsKey(1, 'products');
        expect(readColumnChanges(fakeStorage({ [key]: 'not json' }), key)).toEqual({});
        expect(readColumnChanges(blockedStorage, key)).toEqual({});
        expect(() => storeColumnChanges(blockedStorage, key, { sku: false })).not.toThrow();
    });

    it('reads and stores nothing without a user or a window', () => {
        const storage = fakeStorage();
        storeColumnChanges(storage, null, { sku: false });
        expect(storage.items.size).toBe(0);
        expect(readColumnChanges(storage, null)).toEqual({});
        expect(browserStorage()).toBeNull();
    });
});
