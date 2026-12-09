import { describe, expect, it } from 'vite-plus/test';

import {
    hideableColumns,
    linkColumnKey,
    listColumnsKey,
    parseColumnChanges,
    readColumnChanges,
    shownColumns,
    storeColumnChanges,
    withColumnChange,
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

const keys = (list: ChoosableColumn[]) => list.map((column) => column.key);

// The Products list as slice 1 ships it, plus the hidden-by-default columns of slice 2.
const products: ChoosableColumn[] = [
    { key: 'image', label: 'Image' },
    { key: 'name', label: 'Name', link: true },
    { key: 'sku', label: 'SKU' },
    { key: 'category', label: 'Category' },
    { key: 'type', label: 'Type' },
    { key: 'unit', label: 'Stock unit' },
    { key: 'price', label: 'Sale price' },
    { key: 'barcode', label: 'Barcode', hiddenByDefault: true },
    { key: 'averageCost', label: 'Average cost', hiddenByDefault: true },
];

// The Stock list for a user with products:edit and a stock operation.
const stock: ChoosableColumn[] = [
    { key: 'product', label: 'Product' },
    { key: 'location', label: 'Location' },
    { key: 'onHand', label: 'On hand' },
    { key: 'unit', label: 'Unit' },
    { key: 'value', label: 'Value' },
    { key: 'actions', label: '' },
];

describe('columns that can never be hidden', () => {
    it('shows the link, unlabelled and fixed columns even when marked hidden by default', () => {
        const columns: ChoosableColumn[] = [
            { key: 'name', label: 'Name', hiddenByDefault: true },
            { key: 'status', label: 'Status', fixed: true, hiddenByDefault: true },
            { key: 'actions', label: '', hiddenByDefault: true },
            { key: 'note', label: 'Note', hiddenByDefault: true },
        ];
        expect(keys(shownColumns(columns, {}))).toEqual(['name', 'status', 'actions']);
        expect(keys(hideableColumns(columns))).toEqual(['note']);
    });

    it('takes the first column marked link when several are', () => {
        const columns: ChoosableColumn[] = [
            { key: 'image', label: 'Image' },
            { key: 'name', label: 'Name', link: true },
            { key: 'code', label: 'Code', link: true },
        ];
        expect(linkColumnKey(columns)).toBe('name');
        expect(keys(hideableColumns(columns))).toEqual(['image', 'code']);
    });

    it('has no link column on an empty list', () => {
        expect(linkColumnKey([])).toBeUndefined();
        expect(shownColumns([], { sku: false })).toEqual([]);
    });

    it('never offers or hides the Stock row actions', () => {
        expect(keys(hideableColumns(stock))).toEqual(['location', 'onHand', 'unit', 'value']);
        expect(keys(shownColumns(stock, { actions: false, product: false }))).toEqual(keys(stock));
    });

    it('offers Value only when the page received it', () => {
        const withoutCost = stock.filter((column) => column.key !== 'value');
        expect(keys(hideableColumns(withoutCost))).not.toContain('value');
        expect(keys(shownColumns(withoutCost, { value: true }))).not.toContain('value');
    });

    it('lets Image be hidden on Products while Name keeps the link', () => {
        expect(keys(hideableColumns(products))).toContain('image');
        expect(keys(hideableColumns(products))).not.toContain('name');
        expect(keys(shownColumns(products, { image: false }))).toEqual([
            'name',
            'sku',
            'category',
            'type',
            'unit',
            'price',
        ]);
    });
});

describe('shown columns', () => {
    it('keeps the table order whatever the order of the stored keys', () => {
        expect(keys(shownColumns(products, { averageCost: true, sku: false, barcode: true }))).toEqual([
            'image',
            'name',
            'category',
            'type',
            'unit',
            'price',
            'barcode',
            'averageCost',
        ]);
    });

    it('keeps only the link column when everything else is hidden', () => {
        const everythingHidden = Object.fromEntries(hideableColumns(products).map((column) => [column.key, false]));
        expect(keys(shownColumns(products, everythingHidden))).toEqual(['name']);
    });

    it('returns the same column objects it was given', () => {
        expect(shownColumns(products, {})[0]).toBe(products[0]);
    });
});

describe('changing a column', () => {
    it('round-trips hide then show back to no stored change', () => {
        const hidden = withColumnChange(products, {}, 'sku', false);
        expect(hidden).toEqual({ sku: false });
        expect(withColumnChange(products, hidden, 'sku', true)).toEqual({});
    });

    it('round-trips show then hide of a hidden-by-default column', () => {
        const shown = withColumnChange(products, {}, 'averageCost', true);
        expect(shown).toEqual({ averageCost: true });
        expect(withColumnChange(products, shown, 'averageCost', false)).toEqual({});
    });

    it('does not change the changes it was given', () => {
        const changes = { sku: false };
        withColumnChange(products, changes, 'category', false);
        withColumnChange(products, changes, 'sku', true);
        expect(changes).toEqual({ sku: false });
    });

    it('keeps a column the user may see in another company when ticking one here', () => {
        // Average cost is shown in Alpha (products:edit); in Beta the page doesn't receive it.
        const beta = products.filter((column) => column.key !== 'averageCost');
        const changes = withColumnChange(beta, { averageCost: true }, 'sku', false);
        expect(changes).toEqual({ averageCost: true, sku: false });
        expect(keys(shownColumns(products, changes))).toContain('averageCost');
    });
});

describe('reading stored changes', () => {
    it('falls back to the defaults on an empty or whitespace value', () => {
        expect(parseColumnChanges('')).toEqual({});
        expect(parseColumnChanges('   ')).toEqual({});
        expect(parseColumnChanges('undefined')).toEqual({});
    });

    it('drops values that are not booleans', () => {
        expect(
            parseColumnChanges(
                '{"sku":0,"category":1,"type":"false","unit":null,"price":{},"image":[],"barcode":true}',
            ),
        ).toEqual({ barcode: true });
    });

    it('takes the last of duplicate keys', () => {
        expect(parseColumnChanges('{"sku":false,"sku":true}')).toEqual({ sku: true });
    });

    it('reads numbers and booleans at the top level as no changes', () => {
        expect(parseColumnChanges('true')).toEqual({});
        expect(parseColumnChanges('42')).toEqual({});
    });

    it('handles a huge stored object and ignores its unknown keys', () => {
        const huge = Object.fromEntries(Array.from({ length: 50_000 }, (_, i) => [`col${i}`, i % 2 === 0]));
        const raw = JSON.stringify({ ...huge, sku: false });
        const changes = parseColumnChanges(raw);
        expect(Object.keys(changes)).toHaveLength(50_001);
        expect(keys(shownColumns(products, changes))).toEqual(['image', 'name', 'category', 'type', 'unit', 'price']);
    });

    it('never pollutes Object.prototype from stored JSON', () => {
        const changes = parseColumnChanges(
            '{"__proto__":{"sku":false,"polluted":true},"constructor":{"prototype":{"polluted":true}}}',
        );
        expect(changes).toEqual({});
        expect(({} as Record<string, unknown>).polluted).toBeUndefined();
        expect(({} as Record<string, unknown>).sku).toBeUndefined();
        expect(keys(shownColumns(products, changes))).toEqual(keys(shownColumns(products, {})));
    });

    it('keeps a stored boolean under __proto__ as plain data without touching prototypes', () => {
        const changes = parseColumnChanges('{"__proto__":false,"sku":false}');
        expect(Object.getPrototypeOf(changes)).toBe(Object.prototype);
        expect(keys(shownColumns(products, changes))).not.toContain('sku');
    });
});

describe('column keys that clash with Object.prototype', () => {
    // No list uses these keys today; they guard the helpers against a future column named like a
    // built-in property.
    const odd: ChoosableColumn[] = [
        { key: 'name', label: 'Name' },
        { key: 'constructor', label: 'Maker' },
        { key: 'toString', label: 'Text', hiddenByDefault: true },
    ];

    it('hides and shows a column keyed like a built-in property', () => {
        const columns = odd.slice(0, 2);
        expect(keys(shownColumns(columns, {}))).toEqual(['name', 'constructor']);
        expect(keys(shownColumns(columns, withColumnChange(columns, {}, 'constructor', false)))).toEqual(['name']);
    });

    it('starts a hidden-by-default column keyed `toString` hidden (an inherited property is not a stored change)', () => {
        expect(keys(shownColumns(odd, {}))).toEqual(['name', 'constructor']);
    });

    it('hides a column keyed `__proto__` (stored as a plain entry, not the prototype)', () => {
        const columns: ChoosableColumn[] = [
            { key: 'name', label: 'Name' },
            { key: '__proto__', label: 'Proto' },
        ];
        expect(keys(shownColumns(columns, withColumnChange(columns, {}, '__proto__', false)))).toEqual(['name']);
    });
});

describe('storage', () => {
    it('keeps each user and each list apart', () => {
        const storage = fakeStorage();
        storeColumnChanges(storage, listColumnsKey(1, 'products'), { sku: false });
        expect(readColumnChanges(storage, listColumnsKey(2, 'products'))).toEqual({});
        expect(readColumnChanges(storage, listColumnsKey(1, 'stock-levels'))).toEqual({});
        expect(readColumnChanges(storage, listColumnsKey(11, 'products'))).toEqual({});
        expect(readColumnChanges(storage, listColumnsKey(1, 'products'))).toEqual({ sku: false });
    });

    it('keys nothing by company', () => {
        expect(listColumnsKey(3, 'products')).not.toMatch(/alpha|beta/);
        expect(listColumnsKey(3, 'products')).toBe('list-columns:3:products');
    });

    it('stores a reset as a removed key, and a removal that throws is swallowed', () => {
        const key = listColumnsKey(1, 'products');
        const storage = fakeStorage({ [key]: '{"sku":false}', other: 'kept' });
        storeColumnChanges(storage, key, {});
        expect([...storage.items.keys()]).toEqual(['other']);
        const failing: ColumnStorage = {
            getItem: () => null,
            setItem: () => {},
            removeItem: () => {
                throw new Error('SecurityError');
            },
        };
        expect(() => storeColumnChanges(failing, key, {})).not.toThrow();
    });

    it('reads a broken value as the defaults and the next choice overwrites it', () => {
        const key = listColumnsKey(1, 'products');
        const storage = fakeStorage({ [key]: '{"sku":fal' });
        const changes = readColumnChanges(storage, key);
        expect(changes).toEqual({});
        storeColumnChanges(storage, key, withColumnChange(products, changes, 'type', false));
        expect(storage.items.get(key)).toBe('{"type":false}');
    });

    it('stores only booleans, never column labels or other data', () => {
        const key = listColumnsKey(1, 'products');
        const storage = fakeStorage();
        storeColumnChanges(storage, key, withColumnChange(products, {}, 'barcode', true));
        expect(JSON.parse(storage.items.get(key)!)).toEqual({ barcode: true });
    });
});
