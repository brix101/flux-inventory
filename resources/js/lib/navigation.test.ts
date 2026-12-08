import { SettingsIcon } from 'lucide-react';
import { describe, expect, it } from 'vite-plus/test';

import {
    apps,
    breadcrumbTrail,
    findCurrent,
    groupItems,
    pathInCompany,
    switchCompanyHref,
    visibleApps,
    type NavApp,
} from './navigation';

const can = (granted: string[]) => (permission: string) => granted.includes(permission);

describe('visibleApps', () => {
    it('shows only the items the user may see', () => {
        const settings = visibleApps(apps, can(['users:view'])).find((app) => app.key === 'settings');

        expect(settings?.items.map((item) => item.title)).toEqual(['Users']);
    });

    it('hides a section with no allowed items', () => {
        expect(visibleApps(apps, can([])).map((app) => app.key)).not.toContain('settings');
    });

    it('keeps items that need no permission', () => {
        const open: NavApp[] = [
            { key: 'help', label: 'Help', icon: SettingsIcon, items: [{ title: 'Guide', path: '/help' }] },
        ];

        expect(visibleApps(open, can([]))).toHaveLength(1);
    });
});

describe('pathInCompany', () => {
    it('drops the company segment and the query string', () => {
        expect(pathInCompany('/alpha/settings/users/5?tab=groups')).toBe('/settings/users/5');
        expect(pathInCompany('/alpha')).toBe('/');
    });
});

describe('findCurrent', () => {
    it('selects Settings → Users for a user record', () => {
        const current = findCurrent(apps, '/alpha/settings/users/5');

        expect(current?.app.key).toBe('settings');
        expect(current?.item.title).toBe('Users');
    });

    it('picks the longest matching path', () => {
        const nested: NavApp[] = [
            {
                key: 'inventory',
                label: 'Inventory',
                icon: SettingsIcon,
                items: [
                    { title: 'Stock', path: '/inventory' },
                    { title: 'Moves', path: '/inventory/moves' },
                ],
            },
        ];

        expect(findCurrent(nested, '/alpha/inventory/moves/3')?.item.title).toBe('Moves');
        expect(findCurrent(nested, '/alpha/inventory/levels')?.item.title).toBe('Stock');
    });

    it('does not match a path that only shares a prefix', () => {
        expect(findCurrent(apps, '/alpha/settings/usersettings')).toBeNull();
    });

    it('finds nothing on the dashboard', () => {
        expect(findCurrent(apps, '/alpha/dashboard')).toBeNull();
    });
});

describe('breadcrumbTrail', () => {
    const current = findCurrent(apps, '/alpha/settings/users/5');

    it('starts with the app and the menu item, then what the page adds', () => {
        expect(breadcrumbTrail('alpha', current, [{ label: 'Ana Reyes' }], 'Ana Reyes')).toEqual([
            { label: 'Settings' },
            { label: 'Users', href: '/alpha/settings/users' },
            { label: 'Ana Reyes' },
        ]);
    });

    it('leaves the last menu crumb unlinked when the page adds nothing', () => {
        expect(breadcrumbTrail('alpha', findCurrent(apps, '/alpha/settings/users'), undefined, 'Users')).toEqual([
            { label: 'Settings' },
            { label: 'Users' },
        ]);
    });

    it('falls back to the page title outside the menu', () => {
        expect(breadcrumbTrail('alpha', null, undefined, 'Dashboard')).toEqual([{ label: 'Dashboard' }]);
    });
});

describe('Inventory menu', () => {
    it('comes before Settings', () => {
        expect(apps.map((app) => app.key)).toEqual(['inventory', 'settings']);
    });

    it('gates Products and Units of measure on products:view and Categories on categories:view', () => {
        const inventory = (granted: string[]) =>
            visibleApps(apps, can(granted))
                .find((app) => app.key === 'inventory')
                ?.items.map((item) => item.title);

        expect(inventory(['products:view'])).toEqual(['Products', 'Units of measure']);
        expect(inventory(['categories:view'])).toEqual(['Categories']);
        expect(inventory(['products:view', 'categories:view'])).toEqual(['Products', 'Categories', 'Units of measure']);
        expect(inventory(['catalog:edit'])).toBeUndefined();
    });

    it('selects Inventory → Categories for a category record', () => {
        const current = findCurrent(apps, '/alpha/categories/7');

        expect(current?.app.key).toBe('inventory');
        expect(current?.item.title).toBe('Categories');
        expect(breadcrumbTrail('alpha', current, [{ label: 'Hardware / Fasteners' }], 'Hardware / Fasteners')).toEqual([
            { label: 'Inventory' },
            { label: 'Categories', href: '/alpha/categories' },
            { label: 'Hardware / Fasteners' },
        ]);
    });

    it('selects Units of measure for a new unit and Products for a product', () => {
        expect(findCurrent(apps, '/alpha/units/create')?.item.title).toBe('Units of measure');
        expect(findCurrent(apps, '/alpha/products/12')?.item.title).toBe('Products');
    });

    it('gates Locations on locations:view and picks it for a location record', () => {
        const inventory = (granted: string[]) =>
            visibleApps(apps, can(granted))
                .find((app) => app.key === 'inventory')
                ?.items.map((item) => item.title);

        expect(inventory(['locations:view'])).toEqual(['Locations']);
        expect(inventory(['products:view'])).not.toContain('Locations');
        expect(findCurrent(apps, '/alpha/locations/5')?.item.title).toBe('Locations');
    });

    it('gates Stock on stock-levels:view and Moves on stock-movements:view, and picks Moves on its own path', () => {
        const stockItems = (granted: string[]) =>
            visibleApps(apps, can(granted))
                .find((app) => app.key === 'inventory')
                ?.items.map((item) => item.title)
                .filter((title) => title === 'Stock' || title === 'Moves');

        expect(stockItems(['stock-levels:view'])).toEqual(['Stock']);
        expect(stockItems(['stock-movements:view'])).toEqual(['Moves']);
        expect(stockItems(['stock-movements:create'])).toBeUndefined();
        expect(findCurrent(apps, '/alpha/stock')?.item.title).toBe('Stock');
        expect(findCurrent(apps, '/alpha/stock?product=3')?.item.title).toBe('Stock');
        expect(findCurrent(apps, '/alpha/stock/moves')?.item.title).toBe('Moves');
        expect(findCurrent(apps, '/alpha/stock/moves?kind=receipt')?.item.title).toBe('Moves');
    });
});

describe('Inventory configuration group', () => {
    const inventory = apps.find((app) => app.key === 'inventory')!;

    it('lists the daily screens first, then the setup screens under Configuration', () => {
        expect(inventory.items.map((item) => [item.title, item.group ?? null])).toEqual([
            ['Products', null],
            ['Stock', null],
            ['Moves', null],
            ['Categories', 'Configuration'],
            ['Units of measure', 'Configuration'],
            ['Locations', 'Configuration'],
        ]);
    });

    it('keeps Settings without groups', () => {
        const settings = apps.find((app) => app.key === 'settings')!;

        expect(groupItems(settings.items)).toEqual([{ group: null, items: settings.items }]);
    });

    it('shows only Locations, under Configuration, to a user with only locations:view', () => {
        const visible = visibleApps(apps, can(['locations:view']));

        expect(visible.map((app) => app.key)).toEqual(['inventory']);
        expect(
            groupItems(visible[0].items).map(({ group, items }) => [group, items.map((item) => item.title)]),
        ).toEqual([['Configuration', ['Locations']]]);
    });

    it('drops a group with no visible items', () => {
        const visible = visibleApps(apps, can(['stock-levels:view', 'stock-movements:view']))[0];

        expect(groupItems(visible.items).map(({ group, items }) => [group, items.map((item) => item.title)])).toEqual([
            [null, ['Stock', 'Moves']],
        ]);
    });

    it('groups items that are out of order, keeping the ungrouped ones first', () => {
        const items = [
            { title: 'Setup', path: '/setup', group: 'Configuration' },
            { title: 'Daily', path: '/daily' },
            { title: 'Report', path: '/report', group: 'Reporting' },
            { title: 'More setup', path: '/more', group: 'Configuration' },
        ];

        expect(groupItems(items).map(({ group, items }) => [group, items.map((item) => item.title)])).toEqual([
            [null, ['Daily']],
            ['Configuration', ['Setup', 'More setup']],
            ['Reporting', ['Report']],
        ]);
    });

    it('selects Locations on warehouse pages', () => {
        expect(findCurrent(apps, '/alpha/warehouses/3')?.item.title).toBe('Locations');
        expect(findCurrent(apps, '/alpha/warehouses')?.item.title).toBe('Locations');
        expect(findCurrent(apps, '/alpha/warehouses-old')).toBeNull();
        expect(
            breadcrumbTrail('alpha', findCurrent(apps, '/alpha/warehouses/3'), [{ label: 'North' }], 'North'),
        ).toEqual([{ label: 'Inventory' }, { label: 'Locations', href: '/alpha/locations' }, { label: 'North' }]);
    });

    it('still finds a grouped item as part of its app', () => {
        const current = findCurrent(apps, '/alpha/locations/5');

        expect(current?.app.key).toBe('inventory');
        expect(breadcrumbTrail('alpha', current, undefined, 'Locations')).toEqual([
            { label: 'Inventory' },
            { label: 'Locations' },
        ]);
    });
});

describe('switchCompanyHref', () => {
    it("always opens the other company's dashboard", () => {
        expect(switchCompanyHref('beta')).toBe('/beta/dashboard');
    });
});

describe('navigation edge cases (tester)', () => {
    it('does not match a sibling path with a dash or suffix', () => {
        expect(findCurrent(apps, '/alpha/settings/users-x')).toBeNull();
        expect(findCurrent(apps, '/alpha/settings/users-x/5')).toBeNull();
        expect(findCurrent(apps, '/alpha/settings/groupsadmin')).toBeNull();
    });

    it('matches with a trailing slash, a query string or a hash', () => {
        expect(findCurrent(apps, '/alpha/settings/users/')?.item.title).toBe('Users');
        expect(findCurrent(apps, '/alpha/settings/users?search=ana&page=2')?.item.title).toBe('Users');
        expect(findCurrent(apps, '/alpha/settings/groups/3/edit#members')?.item.title).toBe('Groups');
        expect(findCurrent(apps, '/alpha/settings/audit?cursor=abc')?.item.title).toBe('Audit log');
    });

    it('does not mistake a company code for a menu path', () => {
        // A company coded "settings" on its dashboard.
        expect(findCurrent(apps, '/settings/dashboard')).toBeNull();
        expect(findCurrent(apps, '/settings')).toBeNull();
    });

    it('hides every Settings item for a member with only other apps', () => {
        expect(visibleApps(apps, can(['products:view', 'quotations:view'])).map((app) => app.key)).toEqual([
            'inventory',
        ]);
    });

    it('shows every Settings item for a member holding them all', () => {
        const settings = visibleApps(apps, can(['users:view', 'roles:manage', 'audit:view']))[0];

        expect(settings.key).toBe('settings');
        expect(settings.items.map((item) => item.title)).toEqual(['Users', 'Groups', 'Audit log']);
    });

    it('does not change the shared menu when filtering', () => {
        const counts = apps.map((app) => app.items.length);

        visibleApps(apps, can([]));

        expect(apps.map((app) => app.items.length)).toEqual(counts);
        expect(counts.every((count) => count > 0)).toBe(true);
    });
});
