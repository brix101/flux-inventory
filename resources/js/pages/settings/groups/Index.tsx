import { Link } from '@inertiajs/react';
import { PlusIcon, ShieldIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { visitList } from '@/lib/list-query';
import type { AppOption, Company, GroupSummary } from '@/types';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';

interface GroupRow extends GroupSummary {
    memberCount: number;
    permissionCount: number;
    /** The app key (`"none"` outside an app), only when the list is grouped by app. */
    groupKey?: string;
}

type Filters = {
    search: string | null;
    app: string | null;
    group_by: string | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    groups: NumberedPage<GroupRow>;
    /** The app headers on this page when grouped by app (the contract's `groups`, renamed: that's the page here). */
    groupHeaders: GroupHeader[];
    filters: Filters;
    apps: AppOption[];
}

const columns: Column<GroupRow>[] = [
    {
        key: 'group',
        label: 'Group',
        cell: (group) => (
            <span className="flex items-center gap-2">
                <span className="font-medium">{group.fullName}</span>
                {group.isDefault && <Badge variant="outline">Default</Badge>}
            </span>
        ),
    },
    { key: 'members', label: 'Members', className: 'text-right tabular-nums', cell: (group) => group.memberCount },
    {
        key: 'permissions',
        label: 'Permissions',
        className: 'text-right tabular-nums',
        cell: (group) => group.permissionCount,
    },
];

const groupBy: FilterOption[] = [{ value: 'app', label: 'App' }];

export default function GroupsIndex({ company, groups, groupHeaders, filters, apps }: Props) {
    const path = `/${company.code}/settings/groups`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: groups.current_page }, changes),
        [path, filters, groups.current_page],
    );
    const filterDefinitions: FilterDefinition[] = [
        {
            type: 'select',
            key: 'app',
            label: 'App',
            options: apps.map((app) => ({ value: app.key, label: app.label })),
        },
    ];
    const filtering = Boolean(filters.search || filters.app);

    return (
        <ListPage
            title="Groups"
            description="A person can be in any number of groups. They get every permission their groups give."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                        <PlusIcon />
                        New group
                    </Button>
                </>
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                groupBy={groupBy}
                searchPlaceholder="Search groups"
            />

            <DataTable
                name="groups"
                rows={groups.data}
                columns={columns}
                href={(group) => `${path}/${group.id}`}
                groups={groupHeaders}
                groupOf={(group) => group.groupKey}
                empty={
                    <EmptyState
                        icon={ShieldIcon}
                        title={filtering ? 'No group matches these filters' : 'No groups yet'}
                        action={
                            filtering && (
                                <Button variant="outline" onClick={() => change({ search: null, app: null })}>
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={groups} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
