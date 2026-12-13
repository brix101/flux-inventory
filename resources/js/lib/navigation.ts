import {
    ContactRoundIcon,
    LayoutDashboardIcon,
    PackageIcon,
    SettingsIcon,
    ShoppingCartIcon,
    type LucideIcon,
} from 'lucide-react';

/** A menu page. `path` is relative to the company (`/settings/users`). */
export interface NavItem {
    title: string;
    path: string;
    /** Shown when the user holds this permission, or any of a list. */
    permission?: string | string[];
    /** The sidebar's "+" for this item: its create page, shown only to holders of `permission` (any of a list). */
    create?: NavCreate;
    /** A sub-heading inside its app ("Configuration"); grouped items come after the ungrouped ones. */
    group?: string;
    /** Other paths whose pages belong to this item (Warehouses under Locations); used only for matching. */
    aliases?: string[];
}

/** A quick-create link; `path` is relative to the company like the item's. */
export interface NavCreate {
    path: string;
    permission: string | string[];
    /** The "+" button's accessible name ("New product"). */
    label: string;
}

/** A run of an app's items under one sub-heading; `group` is null for the ungrouped ones. */
export interface NavGroup {
    group: string | null;
    items: NavItem[];
}

export interface NavApp {
    key: string;
    label: string;
    icon: LucideIcon;
    items: NavItem[];
}

export interface Crumb {
    label: string;
    href?: string;
}

export interface CurrentPage {
    app: NavApp;
    item: NavItem;
}

/** The company home: first in the menu and never gated. */
export const dashboard = { title: 'Dashboard', path: '/dashboard', icon: LayoutDashboardIcon };

/**
 * The menu, one entry per app. Add an item only when its screen exists, with the permission its
 * handler checks; hiding it here is only UI.
 */
export const apps: NavApp[] = [
    {
        key: 'inventory',
        label: 'Inventory',
        icon: PackageIcon,
        items: [
            {
                title: 'Products',
                path: '/products',
                permission: 'products:view',
                create: { path: '/products/create', permission: 'products:create', label: 'New product' },
            },
            { title: 'Stock', path: '/stock', permission: 'stock-levels:view' },
            { title: 'Moves', path: '/stock/moves', permission: 'stock-movements:view' },
            {
                title: 'Categories',
                path: '/categories',
                permission: 'categories:view',
                group: 'Configuration',
                create: { path: '/categories/create', permission: 'categories:create', label: 'New category' },
            },
            {
                title: 'Units of measure',
                path: '/units',
                permission: 'products:view',
                group: 'Configuration',
                create: { path: '/units/create', permission: 'catalog:edit', label: 'New unit of measure' },
            },
            {
                title: 'Locations',
                path: '/locations',
                permission: 'locations:view',
                group: 'Configuration',
                aliases: ['/warehouses'],
            },
        ],
    },
    {
        key: 'purchase',
        label: 'Purchase',
        icon: ShoppingCartIcon,
        items: [
            {
                title: 'Purchase orders',
                path: '/purchase-orders',
                permission: 'purchase-orders:view',
                create: {
                    path: '/purchase-orders/create',
                    permission: 'purchase-orders:create',
                    label: 'New purchase order',
                },
            },
            // No "+": a receipt is made from a PO's Receive button.
            { title: 'Receipts', path: '/receipts', permission: 'purchase-orders:view' },
            {
                title: 'Requisitions',
                path: '/requisitions',
                permission: 'requisitions:view',
                create: {
                    path: '/requisitions/create',
                    permission: 'requisitions:create',
                    label: 'New requisition',
                },
            },
        ],
    },
    {
        key: 'contacts',
        label: 'Contacts',
        icon: ContactRoundIcon,
        items: [
            {
                title: 'Contacts',
                path: '/contacts',
                permission: ['customers:view', 'suppliers:view'],
                create: {
                    path: '/contacts/create',
                    permission: ['customers:create', 'suppliers:create'],
                    label: 'New contact',
                },
            },
        ],
    },
    {
        key: 'settings',
        label: 'Settings',
        icon: SettingsIcon,
        items: [
            { title: 'Company', path: '/settings/company', permission: 'settings:view' },
            {
                title: 'Users',
                path: '/settings/users',
                permission: 'users:view',
                create: { path: '/settings/users?invite=1', permission: 'users:manage', label: 'Invite someone' },
            },
            {
                title: 'Groups',
                path: '/settings/groups',
                permission: 'roles:manage',
                create: { path: '/settings/groups/create', permission: 'roles:manage', label: 'New group' },
            },
            { title: 'Audit log', path: '/settings/audit', permission: 'audit:view' },
        ],
    },
];

type Can = (permission: string) => boolean;

/** Whether the user holds the permission, or any of a list; no permission means everyone. */
export function allows(permission: string | string[] | undefined, can: Can): boolean {
    if (permission === undefined) {
        return true;
    }

    return Array.isArray(permission) ? permission.some(can) : can(permission);
}

/** The apps with only the items the user may see; an app left with none is dropped. */
export function visibleApps(menu: NavApp[], can: Can): NavApp[] {
    return menu
        .map((app) => ({ ...app, items: app.items.filter((item) => allows(item.permission, can)) }))
        .filter((app) => app.items.length > 0);
}

/** The item's quick-create link when the user may create there, else null. Only UI: the create page checks again. */
export function createAction(item: NavItem, can: Can): NavCreate | null {
    return item.create && allows(item.create.permission, can) ? item.create : null;
}

/** An app's items by sub-heading: the ungrouped ones first, then each group in menu order. A group with no items has no entry. */
export function groupItems(items: NavItem[]): NavGroup[] {
    const groups: NavGroup[] = [{ group: null, items: items.filter((item) => !item.group) }];

    for (const item of items) {
        if (!item.group) {
            continue;
        }
        const existing = groups.find((entry) => entry.group === item.group);
        if (existing) {
            existing.items.push(item);
        } else {
            groups.push({ group: item.group, items: [item] });
        }
    }

    return groups.filter((entry) => entry.items.length > 0);
}

/** The part of a URL after `/{company}`, without the query string: `/alpha/settings/users/5` → `/settings/users/5`. */
export function pathInCompany(url: string): string {
    const path = url.split(/[?#]/)[0];

    return '/' + path.split('/').slice(2).join('/');
}

/** The menu item whose path is the longest match for the URL, and its app. */
export function findCurrent(menu: NavApp[], url: string): CurrentPage | null {
    const path = pathInCompany(url);
    let best: CurrentPage | null = null;
    let bestLength = 0;

    for (const app of menu) {
        for (const item of app.items) {
            for (const candidate of [item.path, ...(item.aliases ?? [])]) {
                const matches = path === candidate || path.startsWith(candidate + '/');
                if (matches && (!best || candidate.length > bestLength)) {
                    best = { app, item };
                    bestLength = candidate.length;
                }
            }
        }
    }

    return best;
}

/**
 * "Settings / Users / Ana Reyes": the app, its menu item, then the crumbs the page adds. A record page
 * passes `listHref` to link the menu item to the list it came from, filters and page included.
 */
export function breadcrumbTrail(
    companyCode: string,
    current: CurrentPage | null,
    extra: Crumb[] | undefined,
    title: string,
    listHref?: string,
): Crumb[] {
    const added = extra ?? [];

    if (!current) {
        return added.length > 0 ? added : [{ label: title }];
    }

    const item: Crumb =
        added.length > 0
            ? { label: current.item.title, href: listHref ?? `/${companyCode}${current.item.path}` }
            : { label: current.item.title };

    return [{ label: current.app.label }, item, ...added];
}

/** Where "switch to company" goes: always the other company's dashboard (the user's decision). */
export function switchCompanyHref(companyCode: string): string {
    return `/${companyCode}${dashboard.path}`;
}
