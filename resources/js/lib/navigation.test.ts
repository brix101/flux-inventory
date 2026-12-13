import { SettingsIcon } from 'lucide-react';
import { describe, expect, it } from 'vite-plus/test';

import {
    allows,
    apps,
    breadcrumbTrail,
    createAction,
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

    it('links the menu item to the list a record came from', () => {
        const products = findCurrent(apps, '/alpha/products/7');

        expect(
            breadcrumbTrail('alpha', products, [{ label: 'Bolt' }], 'Bolt', '/alpha/products?search=bolt&page=2'),
        ).toEqual([
            { label: 'Inventory' },
            { label: 'Products', href: '/alpha/products?search=bolt&page=2' },
            { label: 'Bolt' },
        ]);
    });
});

describe('Inventory menu', () => {
    it('comes before Purchase, Contacts, then Settings', () => {
        expect(apps.map((app) => app.key)).toEqual(['inventory', 'purchase', 'contacts', 'settings']);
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
        const settings = visibleApps(apps, can(['settings:view', 'users:view', 'roles:manage', 'audit:view']))[0];

        expect(settings.key).toBe('settings');
        expect(settings.items.map((item) => item.title)).toEqual(['Company', 'Users', 'Groups', 'Audit log']);
    });

    it('does not change the shared menu when filtering', () => {
        const counts = apps.map((app) => app.items.length);

        visibleApps(apps, can([]));

        expect(apps.map((app) => app.items.length)).toEqual(counts);
        expect(counts.every((count) => count > 0)).toBe(true);
    });
});

describe('createAction', () => {
    const item = (title: string) => apps.flatMap((app) => app.items).find((entry) => entry.title === title)!;
    const createPaths = (granted: string[]) =>
        apps.flatMap((app) => app.items).map((entry) => [entry.title, createAction(entry, can(granted))?.path ?? null]);
    const ana = can([
        'products:view',
        'products:create',
        'catalog:edit',
        'categories:view',
        'categories:create',
        'customers:view',
        'customers:create',
        'users:view',
        'users:manage',
        'roles:manage',
    ]);

    it('links each create page with the permission its handler checks', () => {
        expect(
            apps.flatMap((app) => app.items).flatMap((entry) => (entry.create ? [[entry.title, entry.create]] : [])),
        ).toEqual([
            ['Products', { path: '/products/create', permission: 'products:create', label: 'New product' }],
            ['Categories', { path: '/categories/create', permission: 'categories:create', label: 'New category' }],
            ['Units of measure', { path: '/units/create', permission: 'catalog:edit', label: 'New unit of measure' }],
            [
                'Purchase orders',
                {
                    path: '/purchase-orders/create',
                    permission: 'purchase-orders:create',
                    label: 'New purchase order',
                },
            ],
            [
                'Requisitions',
                { path: '/requisitions/create', permission: 'requisitions:create', label: 'New requisition' },
            ],
            [
                'Contacts',
                {
                    path: '/contacts/create',
                    permission: ['customers:create', 'suppliers:create'],
                    label: 'New contact',
                },
            ],
            ['Users', { path: '/settings/users?invite=1', permission: 'users:manage', label: 'Invite someone' }],
            ['Groups', { path: '/settings/groups/create', permission: 'roles:manage', label: 'New group' }],
        ]);
    });

    it('shows the "+" only on items with a create path', () => {
        const all = createPaths([
            'products:create',
            'categories:create',
            'catalog:edit',
            'customers:create',
            'users:manage',
            'roles:manage',
            'purchase-orders:create',
            'requisitions:create',
        ]);

        expect(all.filter(([, path]) => path === null).map(([title]) => title)).toEqual([
            'Stock',
            'Moves',
            'Locations',
            'Receipts',
            'Company',
            'Audit log',
        ]);
    });

    it('needs the create permission, not the view one', () => {
        expect(createAction(item('Products'), can(['products:view']))).toBeNull();
        expect(createAction(item('Products'), can(['products:create']))?.path).toBe('/products/create');
        expect(createAction(item('Units of measure'), can(['products:view', 'products:create']))).toBeNull();
        expect(createAction(item('Units of measure'), can(['catalog:edit']))?.path).toBe('/units/create');
        expect(createAction(item('Users'), can(['users:view']))).toBeNull();
        expect(createAction(item('Users'), can(['users:manage']))?.path).toBe('/settings/users?invite=1');
    });

    it('gives an administrator and manager every "+"', () => {
        expect(
            apps
                .flatMap((app) => app.items)
                .filter((entry) => createAction(entry, ana))
                .map((entry) => entry.title),
        ).toEqual(['Products', 'Categories', 'Units of measure', 'Contacts', 'Users', 'Groups']);
    });

    it('accepts any permission of a list', () => {
        const entry = {
            title: 'Contacts',
            path: '/contacts',
            create: { path: '/contacts/create', permission: ['customers:create', 'suppliers:create'], label: 'New' },
        };

        expect(createAction(entry, can(['suppliers:create']))?.path).toBe('/contacts/create');
        expect(createAction(entry, can(['customers:create']))?.path).toBe('/contacts/create');
        expect(createAction(entry, can(['customers:view', 'suppliers:view']))).toBeNull();
    });

    it('returns null for an item without a create path', () => {
        expect(createAction(item('Audit log'), can(['audit:view']))).toBeNull();
    });
});

describe('Purchase menu', () => {
    it('shows Purchase orders with purchase-orders:view, and its "+" only with purchase-orders:create', () => {
        const purchase = (granted: string[]) => visibleApps(apps, can(granted)).find((app) => app.key === 'purchase');
        const orders = apps.flatMap((app) => app.items).find((entry) => entry.title === 'Purchase orders')!;

        expect(purchase(['purchase-orders:view'])?.items.map((item) => item.title)).toEqual([
            'Purchase orders',
            'Receipts',
        ]);
        expect(purchase(['purchase-orders:create'])).toBeUndefined();
        expect(purchase(['products:view', 'suppliers:view'])).toBeUndefined();
        expect(createAction(orders, can(['purchase-orders:view']))).toBeNull();
        expect(createAction(orders, can(['purchase-orders:view', 'purchase-orders:create']))?.path).toBe(
            '/purchase-orders/create',
        );
    });

    it('selects Purchase → Purchase orders for a PO page', () => {
        const current = findCurrent(apps, '/alpha/purchase-orders/12');

        expect(current?.app.key).toBe('purchase');
        expect(current?.item.title).toBe('Purchase orders');
    });

    it('selects Purchase → Receipts for a receipt page, and offers no "+"', () => {
        const current = findCurrent(apps, '/alpha/receipts/7');
        const receipts = apps.flatMap((app) => app.items).find((entry) => entry.title === 'Receipts')!;

        expect(current?.app.key).toBe('purchase');
        expect(current?.item.title).toBe('Receipts');
        expect(receipts.permission).toBe('purchase-orders:view');
        expect(createAction(receipts, can(['purchase-orders:view', 'purchase-orders:receive']))).toBeNull();
    });

    it('shows Requisitions with requisitions:view, and its "+" only with requisitions:create', () => {
        const purchase = (granted: string[]) => visibleApps(apps, can(granted)).find((app) => app.key === 'purchase');
        const requisitions = apps.flatMap((app) => app.items).find((entry) => entry.title === 'Requisitions')!;

        expect(purchase(['requisitions:view'])?.items.map((item) => item.title)).toEqual(['Requisitions']);
        expect(purchase(['requisitions:create'])).toBeUndefined();
        expect(createAction(requisitions, can(['requisitions:view']))).toBeNull();
        expect(createAction(requisitions, can(['requisitions:view', 'requisitions:create']))).toEqual({
            path: '/requisitions/create',
            permission: 'requisitions:create',
            label: 'New requisition',
        });
    });

    it('selects Purchase → Requisitions for a requisition page', () => {
        const current = findCurrent(apps, '/alpha/requisitions/3');

        expect(current?.app.key).toBe('purchase');
        expect(current?.item.title).toBe('Requisitions');
    });
});

describe('allows', () => {
    it('means everyone without a permission, any of a list, and nobody for an empty list', () => {
        expect(allows(undefined, can([]))).toBe(true);
        expect(allows('a', can(['a']))).toBe(true);
        expect(allows('a', can(['b']))).toBe(false);
        expect(allows(['a', 'b'], can(['b']))).toBe(true);
        expect(allows(['a', 'b'], can(['c']))).toBe(false);
        expect(allows([], can(['a']))).toBe(false);
    });
});

describe('visibleApps with permission lists', () => {
    const menu: NavApp[] = [
        {
            key: 'contacts',
            label: 'Contacts',
            icon: SettingsIcon,
            items: [
                { title: 'Contacts', path: '/contacts', permission: ['customers:view', 'suppliers:view'] },
                { title: 'Tags', path: '/tags', permission: ['customers:edit'] },
            ],
        },
    ];

    it('shows an item when the user holds any of its permissions', () => {
        expect(visibleApps(menu, can(['suppliers:view']))[0].items.map((item) => item.title)).toEqual(['Contacts']);
        expect(visibleApps(menu, can(['customers:view', 'customers:edit']))[0].items).toHaveLength(2);
    });

    it('drops the app when no item matches any permission', () => {
        expect(visibleApps(menu, can(['products:view']))).toEqual([]);
    });
});

describe('quick create with the seeded default groups (tester)', () => {
    // Copied by hand from `DEFAULT_GROUPS` in src/access.rs (each group's own permissions; `implies` is followed by
    // listing the implied keys in `holding`). Update these copies whenever a default group's permissions change there.
    const groups: Record<string, string[]> = {
        inventory_user: [
            'dashboard:view',
            'products:view',
            'categories:view',
            'locations:view',
            'stock-levels:view',
            'stock-movements:view',
            'stock-movements:create',
            'stock-movements:transfer',
            'purchase-orders:view',
            'purchase-orders:receive',
            'requisitions:view',
            'requisitions:create',
            'requisitions:edit',
        ],
        inventory_manager: [
            'products:create',
            'products:edit',
            'products:delete',
            'catalog:edit',
            'categories:create',
            'categories:edit',
            'categories:delete',
            'locations:create',
            'locations:edit',
            'locations:delete',
            'stock-levels:edit',
            'stock-movements:adjust',
            'data:export',
        ],
        purchase_user: [
            'dashboard:view',
            'products:view',
            'suppliers:view',
            'suppliers:create',
            'suppliers:edit',
            'purchase-orders:view',
            'purchase-orders:create',
            'purchase-orders:edit',
            'requisitions:view',
            'requisitions:create',
            'requisitions:edit',
        ],
        purchase_manager: [
            'suppliers:delete',
            'purchase-orders:approve',
            'purchase-orders:receive',
            'purchase-orders:cancel',
            'requisitions:approve',
            'requisitions:reject',
            'requisitions:fulfill',
            'requisitions:cancel',
            'partners:edit',
            'data:export',
        ],
        sales_own: [
            'dashboard:view',
            'products:view',
            'customers:view',
            'customers:create',
            'customers:edit',
            'pricelists:view',
            'quotations:view',
            'quotations:create',
            'quotations:edit',
            'quotations:send',
            'quotations:confirm',
            'quotations:cancel',
        ],
        sales_all: ['quotations:view-all'],
        sales_manager: [
            'customers:delete',
            'pricelists:create',
            'pricelists:edit',
            'pricelists:delete',
            'quotations:delete',
            'partners:edit',
            'data:export',
        ],
        settings_admin: [
            'dashboard:view',
            'users:view',
            'users:manage',
            'roles:manage',
            'settings:view',
            'settings:edit',
            'audit:view',
            'data:export',
        ],
    };
    const holding = (...keys: string[]) => can(keys.flatMap((key) => groups[key]));
    const plusTitles = (granted: (permission: string) => boolean) =>
        visibleApps(apps, granted)
            .flatMap((app) => app.items)
            .filter((entry) => createAction(entry, granted))
            .map((entry) => entry.title);
    const entry = (title: string) => apps.flatMap((app) => app.items).find((item) => item.title === title)!;

    it('gives purchase rights alone the Purchase orders, Requisitions and Contacts "+", sales rights only the Contacts one', () => {
        expect(plusTitles(holding('purchase_user', 'purchase_manager'))).toEqual([
            'Purchase orders',
            'Requisitions',
            'Contacts',
        ]);
        expect(plusTitles(holding('sales_own', 'sales_all', 'sales_manager'))).toEqual(['Contacts']);
        expect(plusTitles(holding('purchase_user'))).toEqual(['Purchase orders', 'Requisitions', 'Contacts']);
        expect(plusTitles(holding('sales_own'))).toEqual(['Contacts']);
    });

    it('gives carl in Alpha (Sales all documents, Inventory User) the Requisitions and Contacts "+" but none on Users or Groups', () => {
        const carl = holding('sales_own', 'sales_all', 'inventory_user');

        expect(plusTitles(carl)).toEqual(['Requisitions', 'Contacts']);
        expect(visibleApps(apps, carl).map((app) => app.key)).toEqual(['inventory', 'purchase', 'contacts']);
        expect(createAction(entry('Users'), carl)).toBeNull();
        expect(createAction(entry('Groups'), carl)).toBeNull();
        expect(
            visibleApps(apps, carl)
                .map((app) => app.key)
                .includes('settings'),
        ).toBe(false);
    });

    it('gives dana in Alpha (Inventory Manager, Purchase User) the catalog, Purchase orders and Contacts "+" but none in Settings', () => {
        expect(plusTitles(holding('inventory_user', 'inventory_manager', 'purchase_user'))).toEqual([
            'Products',
            'Categories',
            'Units of measure',
            'Purchase orders',
            'Requisitions',
            'Contacts',
        ]);
    });

    it('gives an Administrator only (no inventory group) the Users and Groups "+"', () => {
        expect(plusTitles(holding('settings_admin'))).toEqual(['Users', 'Groups']);
    });

    it('gives ben in Beta (Administrator, Inventory Manager, Purchase Manager) every "+"', () => {
        expect(plusTitles(holding('settings_admin', 'inventory_user', 'inventory_manager', 'purchase_user'))).toEqual([
            'Products',
            'Categories',
            'Units of measure',
            'Purchase orders',
            'Requisitions',
            'Contacts',
            'Users',
            'Groups',
        ]);
    });

    it('never shows a "+" on an item the user cannot see', () => {
        // A users:manage override without users:view: the Users item (and its "+") stays hidden.
        expect(plusTitles(can(['users:manage']))).toEqual([]);
    });

    it('needs the exact create permission: neighbours and edit permissions are not enough', () => {
        const editors = can(['products:view', 'products:edit', 'categories:view', 'categories:edit', 'users:view']);

        expect(plusTitles(editors)).toEqual([]);
    });

    it('refuses an unknown permission and an empty list', () => {
        const unknown = {
            title: 'X',
            path: '/x',
            create: { path: '/x/create', permission: 'x:create', label: 'New x' },
        };
        const empty = { title: 'X', path: '/x', create: { path: '/x/create', permission: [], label: 'New x' } };
        const everything = () => true;

        expect(createAction(unknown, can(['products:create']))).toBeNull();
        expect(createAction(empty, everything)).toBeNull();
        expect(createAction({ title: 'X', path: '/x' }, everything)).toBeNull();
    });

    it('returns the item’s own create entry, unchanged', () => {
        expect(createAction(entry('Products'), can(['products:create']))).toBe(entry('Products').create);
    });

    it('opens a page of the same menu item, in the company, with no company code in the path', () => {
        for (const item of apps.flatMap((app) => app.items)) {
            if (!item.create) {
                continue;
            }

            expect(item.create.path.startsWith('/')).toBe(true);
            expect(item.create.path.startsWith('//')).toBe(false);
            expect(findCurrent(apps, `/alpha${item.create.path}`)?.item.title).toBe(item.title);
            expect(item.create.label.trim()).not.toBe('');
        }
    });

    it('names only permissions that exist in src/access.rs', () => {
        const known = new Set([
            ...Object.values(groups).flat(),
            'customers:delete',
            'suppliers:delete',
            'pricelists:create',
            'pricelists:edit',
            'pricelists:delete',
            'quotations:delete',
            'purchase-orders:approve',
            'purchase-orders:receive',
            'purchase-orders:cancel',
            'requisitions:approve',
            'requisitions:reject',
            'requisitions:fulfill',
            'requisitions:cancel',
        ]);
        const named = apps
            .flatMap((app) => app.items)
            .flatMap((item) => [item.permission ?? [], item.create?.permission ?? []].flat());

        expect(named.filter((permission) => !known.has(permission))).toEqual([]);
    });
});

describe('allows edge cases (tester)', () => {
    it('asks can() for each listed permission until one matches, and never for an empty string list', () => {
        const asked: string[] = [];
        const spy = (permission: string) => {
            asked.push(permission);
            return permission === 'b';
        };

        expect(allows(['a', 'b', 'c'], spy)).toBe(true);
        expect(asked).toEqual(['a', 'b']);
        expect(allows('', can(['a']))).toBe(false);
    });

    it('lets visibleApps treat a single-item list like the plain string', () => {
        const menu = (permission: string | string[]): NavApp[] => [
            { key: 'x', label: 'X', icon: SettingsIcon, items: [{ title: 'X', path: '/x', permission }] },
        ];

        expect(visibleApps(menu(['users:view']), can(['users:view']))).toEqual(
            menu(['users:view']).map((app) => ({ ...app })),
        );
        expect(visibleApps(menu(['users:view']), can([]))).toEqual([]);
        expect(visibleApps(menu([]), () => true)).toEqual([]);
    });
});

describe('Contacts menu', () => {
    const contacts = (granted: string[]) =>
        visibleApps(apps, can(granted))
            .find((app) => app.key === 'contacts')
            ?.items.map((item) => item.title);
    const item = apps.find((app) => app.key === 'contacts')!.items[0];

    it('shows Contacts with either view permission, and nothing without', () => {
        expect(contacts(['customers:view'])).toEqual(['Contacts']);
        expect(contacts(['suppliers:view'])).toEqual(['Contacts']);
        expect(contacts(['customers:create', 'suppliers:create', 'partners:edit'])).toBeUndefined();
    });

    it('shows the "+" with either create permission', () => {
        expect(createAction(item, can(['customers:create']))?.path).toBe('/contacts/create');
        expect(createAction(item, can(['suppliers:create']))?.path).toBe('/contacts/create');
        expect(createAction(item, can(['customers:view', 'suppliers:view', 'partners:edit']))).toBeNull();
    });

    it('selects Contacts on the list, the new-contact page and a contact, with its trail', () => {
        expect(findCurrent(apps, '/alpha/contacts?status=all')?.item.title).toBe('Contacts');
        expect(findCurrent(apps, '/alpha/contacts/create')?.item.title).toBe('Contacts');
        const current = findCurrent(apps, '/alpha/contacts/12');

        expect(current?.app.key).toBe('contacts');
        expect(breadcrumbTrail('alpha', current, [{ label: 'Acme Trading' }], 'Acme Trading')).toEqual([
            { label: 'Contacts' },
            { label: 'Contacts', href: '/alpha/contacts' },
            { label: 'Acme Trading' },
        ]);
        expect(findCurrent(apps, '/alpha/contactsx')).toBeNull();
    });
});
