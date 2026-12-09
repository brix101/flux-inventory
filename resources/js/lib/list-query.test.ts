import { describe, expect, it } from 'vite-plus/test';

import {
    backToListUrl,
    formatCount,
    isDifferentSearch,
    listQuery,
    listQueryFromSearch,
    listUrl,
    nextSort,
    pageButtons,
    pageRange,
    recordUrl,
    visitOptions,
    withGroupHeaders,
} from './list-query';
import type { PageLink } from '@/types/list';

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

describe('page size and group by', () => {
    it('goes back to page 1 when the page size changes', () => {
        expect(listQuery({ search: 'ana', page: 4, per_page: 50 }, { per_page: 100 })).toEqual({
            search: 'ana',
            per_page: '100',
        });
    });

    it('goes back to page 1 when group by changes or is turned off', () => {
        expect(listQuery({ sort: '-price', page: 3 }, { group_by: 'category' })).toEqual({
            sort: '-price',
            group_by: 'category',
        });
        expect(listQuery({ group_by: 'category', page: 3 }, { group_by: null })).toEqual({});
    });

    it('keeps the page size and group by when only the page changes', () => {
        expect(listQuery({ per_page: 100, group_by: 'type', page: 1 }, { page: 2 })).toEqual({
            per_page: '100',
            group_by: 'type',
            page: '2',
        });
    });
});

describe('pageRange', () => {
    it('shows the rows on this page and the total, with thousands separators', () => {
        expect(pageRange({ from: 1, to: 50, total: 1240 })).toBe('1–50 of 1,240');
        expect(pageRange({ from: 1201, to: 1240, total: 1240 })).toBe('1,201–1,240 of 1,240');
        expect(pageRange({ from: 1, to: 1, total: 1 })).toBe('1–1 of 1');
    });

    it('shows nothing on an empty list or a page past the end', () => {
        expect(pageRange({ from: null, to: null, total: 0 })).toBeNull();
        expect(pageRange({ from: null, to: null, total: 120 })).toBeNull();
    });

    it('formats counts', () => {
        expect(formatCount(1234567)).toBe('1,234,567');
        expect(formatCount(0)).toBe('0');
    });
});

describe('pageButtons', () => {
    const link = (page: number, active = false): PageLink => ({
        url: `/alpha/products?page=${page}`,
        label: String(page),
        page,
        active,
    });
    const gap: PageLink = { url: null, label: '...', active: false };
    // Page 10 of 25 with one page each side: 1 2 … 9 10 11 … 24 25.
    const links: PageLink[] = [
        { url: '/alpha/products?page=9', label: '&laquo; Previous', page: 9, active: false },
        link(1),
        link(2),
        gap,
        link(9),
        link(10, true),
        link(11),
        gap,
        link(24),
        link(25),
        { url: '/alpha/products?page=11', label: 'Next &raquo;', page: 11, active: false },
    ];

    it('drops the framework Previous/Next and shows gaps as "…"', () => {
        const buttons = pageButtons(links);

        expect(buttons.map((button) => (button.type === 'gap' ? '…' : String(button.page)))).toEqual([
            '1',
            '2',
            '…',
            '9',
            '10',
            '11',
            '…',
            '24',
            '25',
        ]);
        expect(JSON.stringify(buttons)).not.toContain('&laquo;');
        expect(JSON.stringify(buttons)).not.toContain('&raquo;');
    });

    it('keeps each page URL and marks the current page', () => {
        const buttons = pageButtons(links);

        expect(buttons[4]).toEqual({ type: 'page', page: 10, url: '/alpha/products?page=10', active: true });
        expect(buttons.filter((button) => button.type === 'page' && button.active)).toHaveLength(1);
    });

    it('gives the two gaps different keys', () => {
        const keys = pageButtons(links).flatMap((button) => (button.type === 'gap' ? [button.key] : []));

        expect(new Set(keys).size).toBe(2);
    });

    it('gives a single page one button, and no links none', () => {
        expect(pageButtons([links[0], link(1, true), links[10]])).toEqual([
            { type: 'page', page: 1, url: '/alpha/products?page=1', active: true },
        ]);
        expect(pageButtons([])).toEqual([]);
    });
});

describe('withGroupHeaders', () => {
    const rows = [
        { id: 1, groupKey: '3' },
        { id: 2, groupKey: '3' },
        { id: 3, groupKey: '7' },
        { id: 4, groupKey: 'none' },
    ];
    const shape = (items: ReturnType<typeof withGroupHeaders<(typeof rows)[number]>>) =>
        items.map((item) => (item.type === 'header' ? `[${item.key}]` : item.row.id));

    it("puts a header before each group's first row", () => {
        expect(shape(withGroupHeaders(rows, (row) => row.groupKey))).toEqual(['[3]', 1, 2, '[7]', 3, '[none]', 4]);
    });

    it('puts no headers in an ungrouped list', () => {
        expect(shape(withGroupHeaders(rows))).toEqual([1, 2, 3, 4]);
    });

    it('gives a row without a group key no header', () => {
        const mixed: { id: number; groupKey?: string }[] = [{ id: 1 }, { id: 2, groupKey: '3' }, { id: 3 }];

        const items = withGroupHeaders(mixed, (row) => row.groupKey);

        expect(items.map((item) => (item.type === 'header' ? `[${item.key}]` : item.row.id))).toEqual([1, '[3]', 2, 3]);
    });

    it('gives an empty page no headers', () => {
        expect(withGroupHeaders([], (row: { groupKey: string }) => row.groupKey)).toEqual([]);
    });

    it('gives each header a unique id even if a key comes back later on the page', () => {
        const items = withGroupHeaders(
            [{ groupKey: 'a' }, { groupKey: 'b' }, { groupKey: 'a' }],
            (row) => row.groupKey,
        );
        const ids = items.flatMap((item) => (item.type === 'header' ? [item.id] : []));

        expect(ids).toHaveLength(3);
        expect(new Set(ids).size).toBe(3);
    });
});

describe('recordUrl', () => {
    it('keeps the list query and the page, leaving out page 1', () => {
        expect(recordUrl('/alpha/products', 7, { search: 'bolt', sort: '-name', group_by: null, page: 2 })).toBe(
            '/alpha/products/7?search=bolt&sort=-name&page=2',
        );
        expect(recordUrl('/alpha/products', 7, { search: null, per_page: 25, page: 1 })).toBe(
            '/alpha/products/7?per_page=25',
        );
        expect(recordUrl('/alpha/contacts', 3, { page: 1 })).toBe('/alpha/contacts/3');
        expect(recordUrl('/alpha/contacts', 3, {})).toBe('/alpha/contacts/3');
    });
});

describe('listQueryFromSearch', () => {
    it('reads the query string with or without the question mark', () => {
        expect(listQueryFromSearch('?search=bolt%20m8&page=2')).toEqual({ search: 'bolt m8', page: '2' });
        expect(listQueryFromSearch('role=customer')).toEqual({ role: 'customer' });
        expect(listQueryFromSearch('')).toEqual({});
    });
});

describe('backToListUrl', () => {
    it('keeps the list query and goes to the page holding the record', () => {
        expect(backToListUrl('/alpha/products', '?search=bolt&per_page=25&page=1', 2)).toBe(
            '/alpha/products?search=bolt&per_page=25&page=2',
        );
    });

    it('leaves out page 1', () => {
        expect(backToListUrl('/alpha/products', '?search=bolt&page=3', 1)).toBe('/alpha/products?search=bolt');
    });

    it("keeps the URL's page when the server names none", () => {
        expect(backToListUrl('/alpha/contacts', '?sort=-name&page=4')).toBe('/alpha/contacts?sort=-name&page=4');
        expect(backToListUrl('/alpha/contacts', '')).toBe('/alpha/contacts');
    });
});

describe('record links (tester)', () => {
    it('encodes searches the server reads back, and drops empty filters', () => {
        expect(recordUrl('/alpha/products', 7, { search: 'bolt m8 & 50%', status: '', category: null, page: 3 })).toBe(
            '/alpha/products/7?search=bolt+m8+%26+50%25&page=3',
        );
        expect(listQueryFromSearch('?search=bolt+m8+%26+50%25&page=3')).toEqual({ search: 'bolt m8 & 50%', page: '3' });
    });

    it('goes back to the page holding the record even when the URL names none', () => {
        expect(backToListUrl('/alpha/products', '', 2)).toBe('/alpha/products?page=2');
        expect(backToListUrl('/alpha/products', '?per_page=25&page=1', 1)).toBe('/alpha/products?per_page=25');
    });

    it('round-trips a record link back to its list on the same page', () => {
        const query = { search: 'bolt', sort: '-name', group_by: 'category', per_page: 25, page: 2 };
        const link = recordUrl('/alpha/products', 7, query);
        const search = link.slice(link.indexOf('?'));

        expect(backToListUrl('/alpha/products', search, 2)).toBe(
            '/alpha/products?search=bolt&sort=-name&group_by=category&per_page=25&page=2',
        );
    });
});
