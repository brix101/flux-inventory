import { describe, expect, it } from 'vite-plus/test';

import { listQuery, listUrl, nextSort, isDifferentSearch, visitOptions } from './list-query';

describe('listQuery', () => {
    it('drops empty values', () => {
        expect(listQuery({ search: 'ana', group: null, sort: undefined }, { search: '  ' })).toEqual({});
        expect(listQuery({ search: 'ana', group: '', sort: '-name' }, {})).toEqual({ search: 'ana', sort: '-name' });
    });

    it('resets the page when a filter, the search or the sort changes', () => {
        const current = { search: 'ana', group: 3, page: 2 };

        expect(listQuery(current, { group: 4 })).toEqual({ search: 'ana', group: '4' });
        expect(listQuery(current, { search: 'ben' })).toEqual({ search: 'ben', group: '3' });
        expect(listQuery(current, { sort: '-name' })).toEqual({ search: 'ana', group: '3', sort: '-name' });
        expect(listQuery({ event: 'created', cursor: 'abc' }, { event: 'updated' })).toEqual({ event: 'updated' });
    });

    it('keeps the filters when only the page changes', () => {
        expect(listQuery({ search: 'ana', group: 3, page: 2 }, { page: 3 })).toEqual({
            search: 'ana',
            group: '3',
            page: '3',
        });
    });

    it('removes a filter set to null', () => {
        expect(listQuery({ search: 'ana', group: 3, page: 2 }, { group: null })).toEqual({ search: 'ana' });
    });
});

describe('listUrl', () => {
    it('builds the URL, or the bare path with nothing left', () => {
        expect(listUrl('/alpha/settings/users', { search: 'ana', page: 2 }, { sort: '-name' })).toBe(
            '/alpha/settings/users?search=ana&sort=-name',
        );
        expect(listUrl('/alpha/settings/users', { search: 'ana' }, { search: '' })).toBe('/alpha/settings/users');
        expect(listUrl('/a', { search: 'a&b=c' }, {})).toBe('/a?search=a%26b%3Dc');
    });
});

describe('nextSort', () => {
    it('sorts ascending first, then descending', () => {
        expect(nextSort(null, 'name')).toBe('name');
        expect(nextSort('name', 'name')).toBe('-name');
        expect(nextSort('-name', 'name')).toBe('name');
        expect(nextSort('-email', 'name')).toBe('name');
    });
});

describe('list query edge cases (tester)', () => {
    it('keeps a zero value, which is not empty', () => {
        expect(listQuery({}, { group: 0 })).toEqual({ group: '0' });
    });

    it('trims the search and drops a search of only spaces', () => {
        expect(listQuery({}, { search: '  ana  ' })).toEqual({ search: 'ana' });
        expect(listQuery({ search: 'ana', page: 3 }, { search: '\t ' })).toEqual({});
    });

    it('drops the page when it is set to null', () => {
        expect(listQuery({ search: 'ana', page: 2 }, { page: null })).toEqual({ search: 'ana' });
    });

    it('encodes %, _, & and # in the URL', () => {
        expect(listUrl('/alpha/settings/users', {}, { search: '50%_a&b#c' })).toBe(
            '/alpha/settings/users?search=50%25_a%26b%23c',
        );
    });

    it('resets the audit cursor when the sort or a date changes, keeps it when only paging', () => {
        expect(listQuery({ event: 'x', cursor: 'abc' }, { from: '2026-01-01' })).toEqual({
            event: 'x',
            from: '2026-01-01',
        });
        expect(listQuery({ event: 'x' }, { cursor: 'def' })).toEqual({ event: 'x', cursor: 'def' });
    });

    it('clearing every filter at once goes back to the bare list', () => {
        expect(
            listUrl(
                '/alpha/settings/users',
                { search: 'ana', group: 3, sort: '-name', page: 2 },
                { search: null, group: null },
            ),
        ).toBe('/alpha/settings/users?sort=-name');
    });
});

describe('visitOptions', () => {
    it('replaces the history entry while typing in the search box', () => {
        expect(visitOptions({ search: 'an' }).replace).toBe(true);
        expect(visitOptions({ search: '' }).replace).toBe(true);
    });

    it('adds a history entry for a filter chip, a removed chip, Clear filters, the sort and the page', () => {
        expect(visitOptions({ group: '3' }).replace).toBe(false);
        expect(visitOptions({ group: null }).replace).toBe(false);
        expect(visitOptions({ search: null, group: null }).replace).toBe(false);
        expect(visitOptions({ from: '2026-01-01', to: '2026-01-31' }).replace).toBe(false);
        expect(visitOptions({ sort: '-name' }).replace).toBe(false);
        expect(visitOptions({ page: 2 }).replace).toBe(false);
        expect(visitOptions({ cursor: 'abc' }).replace).toBe(false);
    });

    it('keeps the toolbar state and the scroll position', () => {
        expect(visitOptions({ group: '3' })).toMatchObject({ preserveState: true, preserveScroll: true });
    });
});

describe('isDifferentSearch', () => {
    it("ignores the answer to the box's own search, so typing on isn't overwritten", () => {
        // Typed "an" (sent), then "a" more: the response for "an" must not reset the box.
        expect(isDifferentSearch('an', 'an')).toBe(false);
        expect(isDifferentSearch('an ', 'an')).toBe(false);
    });

    it('follows Clear filters and the back button', () => {
        expect(isDifferentSearch('', 'ana')).toBe(true);
        expect(isDifferentSearch('an', 'ana')).toBe(true);
    });
});
