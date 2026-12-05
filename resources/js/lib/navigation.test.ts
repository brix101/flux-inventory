import { SettingsIcon } from 'lucide-react';
import { describe, expect, it } from 'vite-plus/test';

import {
    apps,
    breadcrumbTrail,
    findCurrent,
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
        expect(visibleApps(apps, can(['products:view', 'quotations:view']))).toEqual([]);
    });

    it('shows every Settings item for a member holding them all', () => {
        const settings = visibleApps(apps, can(['users:view', 'roles:manage', 'audit:view']))[0];

        expect(settings.items.map((item) => item.title)).toEqual(['Users', 'Groups', 'Audit log']);
    });

    it('does not change the shared menu when filtering', () => {
        visibleApps(apps, can([]));

        expect(apps[0].items).toHaveLength(3);
    });
});
