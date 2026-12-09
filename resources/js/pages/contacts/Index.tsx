import { Link } from '@inertiajs/react';
import { ContactRoundIcon, PlusIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { nextSort, recordUrl, visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { PartnerRole, PartnerRow, PartnerStatus } from '@/types/contacts';
import type { Column, FilterDefinition, FilterOption, ListQuery, NumberedPage } from '@/types/list';

type Filters = {
    search: string | null;
    role: PartnerRole | null;
    status: 'active' | 'hidden' | 'archived' | 'all' | null;
    sort: string | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    partners: NumberedPage<PartnerRow>;
    filters: Filters;
    /** The roles the user may view, offered as the Role filter. */
    roles: FilterOption[];
    canCreate: boolean;
}

const ROLE_LABELS: Record<PartnerRole, string> = { customer: 'Customer', supplier: 'Supplier' };

/** The status badge on a row; the Status filter names the company the same way. */
function statusBadge(status: Exclude<PartnerStatus, 'active'>, company: Company): string {
    return status === 'hidden' ? `Hidden in ${company.name}` : 'Archived';
}

function Muted({ children }: { children: string }) {
    return <span className="text-muted-foreground">{children}</span>;
}

export default function ContactsIndex({ company, partners, filters, roles, canCreate }: Props) {
    const path = `/${company.code}/contacts`;
    const sort = filters.sort ?? 'name';
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: partners.current_page }, changes),
        [path, filters, partners.current_page],
    );

    const columns: Column<PartnerRow>[] = [
        {
            key: 'name',
            label: 'Name',
            sort: 'name',
            cell: (partner) => (
                <span className="flex items-center gap-2">
                    <span className="font-medium">{partner.name}</span>
                    {partner.status !== 'active' && (
                        <Badge variant="outline">{statusBadge(partner.status, company)}</Badge>
                    )}
                </span>
            ),
        },
        {
            key: 'roles',
            label: 'Roles',
            cell: (partner) => (
                <span className="flex flex-wrap gap-1">
                    {partner.roles.map((role) => (
                        <Badge key={role} variant="secondary">
                            {ROLE_LABELS[role]}
                        </Badge>
                    ))}
                </span>
            ),
        },
        {
            key: 'taxId',
            label: 'Tax ID',
            className: 'font-mono text-xs',
            cell: (partner) => partner.taxId ?? <Muted>None</Muted>,
        },
        { key: 'email', label: 'Email', cell: (partner) => partner.email ?? <Muted>None</Muted> },
        { key: 'phone', label: 'Phone', cell: (partner) => partner.phone ?? <Muted>None</Muted> },
        { key: 'owner', label: 'Owner', cell: (partner) => partner.owner },
    ];

    const filterDefinitions: FilterDefinition[] = [
        ...(roles.length > 1 ? [{ type: 'select' as const, key: 'role', label: 'Role', options: roles }] : []),
        {
            type: 'select',
            key: 'status',
            label: 'Status',
            options: [
                { value: 'active', label: 'Active' },
                { value: 'hidden', label: `Hidden in ${company.name}` },
                { value: 'archived', label: 'Archived' },
                { value: 'all', label: 'All' },
            ],
        },
    ];
    const filtering = Boolean(filters.search || filters.role || filters.status);

    return (
        <ListPage
            title="Contacts"
            description="Customers and suppliers every company shares. Terms, notes and Hide here are this company's own."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {canCreate && (
                        <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                            <PlusIcon />
                            New contact
                        </Button>
                    )}
                </>
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                searchPlaceholder="Search name, tax ID, email or phone"
            />

            <DataTable
                name="contacts"
                rows={partners.data}
                columns={columns}
                href={(partner) => recordUrl(path, partner.id, { ...filters, page: partners.current_page })}
                sort={sort}
                onSort={(column) => change({ sort: nextSort(sort, column) })}
                empty={
                    <EmptyState
                        icon={ContactRoundIcon}
                        title={filtering ? 'No contact matches these filters' : 'No contacts yet'}
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() => change({ search: null, role: null, status: null })}
                                >
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={partners} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
