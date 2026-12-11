import { describe, expect, it } from 'vite-plus/test';

import { exportErrorMessage, exportUrl, fileNameFrom } from './export';

describe('exportUrl', () => {
    it('keeps the search, filters, sort, group by and page size', () => {
        expect(
            exportUrl('/alpha/products', {
                search: 'bolt',
                category: 4,
                type: 'stocked',
                status: 'all',
                sort: '-sku',
                group_by: 'category',
                per_page: 100,
            }),
        ).toBe(
            '/alpha/products/export?search=bolt&category=4&type=stocked&status=all&sort=-sku&group_by=category&per_page=100',
        );
    });

    it('drops the page and the audit cursor', () => {
        expect(exportUrl('/alpha/products', { search: 'bolt', page: 3 })).toBe('/alpha/products/export?search=bolt');
        expect(exportUrl('/alpha/settings/audit', { event: 'product.updated', cursor: 'abc' })).toBe(
            '/alpha/settings/audit/export?event=product.updated',
        );
    });

    it('drops empty values and has no query string without filters', () => {
        expect(exportUrl('/alpha/settings/users', { search: '  ', group: null, sort: undefined, page: 1 })).toBe(
            '/alpha/settings/users/export',
        );
    });

    it('encodes values and trims them', () => {
        expect(exportUrl('/alpha/products', { search: ' nuts & bolts ' })).toBe(
            '/alpha/products/export?search=nuts+%26+bolts',
        );
    });
});

describe('fileNameFrom', () => {
    it('reads a quoted file name', () => {
        expect(fileNameFrom('attachment; filename="products-alpha-2026-12-07.xlsx"')).toBe(
            'products-alpha-2026-12-07.xlsx',
        );
    });

    it('reads an unquoted file name', () => {
        expect(fileNameFrom('attachment; filename=users-beta-2026-12-07.xlsx')).toBe('users-beta-2026-12-07.xlsx');
        expect(fileNameFrom('attachment; filename=groups.xlsx; size=10')).toBe('groups.xlsx');
    });

    it('prefers the encoded filename* over filename', () => {
        expect(fileNameFrom(`attachment; filename="audit.xlsx"; filename*=UTF-8''audit%20log%E2%80%93alpha.xlsx`)).toBe(
            'audit log–alpha.xlsx',
        );
    });

    it('falls back to filename when filename* is malformed', () => {
        expect(fileNameFrom(`attachment; filename*=UTF-8''bad%E2.xlsx; filename="good.xlsx"`)).toBe('good.xlsx');
    });

    it('unescapes quoted characters and drops folders', () => {
        expect(fileNameFrom('attachment; filename="say \\"hi\\".xlsx"')).toBe('say "hi".xlsx');
        expect(fileNameFrom('attachment; filename="../../etc/products.xlsx"')).toBe('products.xlsx');
    });

    it('is null without a name', () => {
        expect(fileNameFrom(null)).toBeNull();
        expect(fileNameFrom('')).toBeNull();
        expect(fileNameFrom('attachment')).toBeNull();
        expect(fileNameFrom('attachment; filename=""')).toBeNull();
    });
});

describe('exportErrorMessage', () => {
    it('shows the first validation error', () => {
        expect(
            exportErrorMessage(422, {
                message: 'More than 10,000 rows. Narrow the filters.',
                errors: { export: ['More than 10,000 rows. Narrow the filters.'] },
            }),
        ).toBe('More than 10,000 rows. Narrow the filters.');
        expect(exportErrorMessage(422, { errors: { sort: 'The sort is invalid.' } })).toBe('The sort is invalid.');
    });

    it('shows the server message when there are no field errors', () => {
        expect(exportErrorMessage(403, { message: 'This action is unauthorized.' })).toBe(
            'This action is unauthorized.',
        );
    });

    it('falls back by status when the body says nothing', () => {
        expect(exportErrorMessage(403, null)).toBe('You may not export this list.');
        expect(exportErrorMessage(401, 'not json')).toBe('Your session has ended. Log in again to export.');
        expect(exportErrorMessage(500, {})).toBe('The export failed. Try again.');
    });

    it('words too many exports itself, whatever the body says', () => {
        expect(exportErrorMessage(429, { message: 'Too Many Requests' })).toBe(
            'Too many exports. Try again in a minute.',
        );
        expect(exportErrorMessage(429, null)).toBe('Too many exports. Try again in a minute.');
    });
});
