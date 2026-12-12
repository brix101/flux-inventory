import { Link } from '@inertiajs/react';
import { PlusIcon, ShoppingCartIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { formatDate } from '@/lib/history';
import { nextSort, recordUrl, visitList } from '@/lib/list-query';
import { formatMoney } from '@/lib/money';
import { cn } from '@/lib/utils';
import type { Company } from '@/types';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';
import type { PoState, PurchaseOrderListFilters, PurchaseOrderListRow } from '@/types/purchasing';

interface Props {
    company: Company;
    purchaseOrders: NumberedPage<PurchaseOrderListRow>;
    /** The group headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: PurchaseOrderListFilters;
    /** Every state, in workflow order. */
    states: FilterOption[];
    /** The suppliers of this company's POs. */
    suppliers: FilterOption[];
    /** The product of `?product=` (the product page's Purchased button), for its chip. */
    productFilter: FilterOption | null;
    canCreate: boolean;
}

const GROUP_BY: FilterOption[] = [
    { value: 'state', label: 'State' },
    { value: 'supplier', label: 'Supplier' },
];

/**
 * The dot beside each state's label, in theme colours only: muted for a draft, a hollow accent while
 * waiting for approval, the accent once approved (lighter while partly received), settled grey when
 * received, red when cancelled.
 */
const STATE_DOTS: Record<PoState, string> = {
    draft: 'bg-muted-foreground/40',
    to_approve: 'ring-1 ring-primary ring-inset',
    approved: 'bg-primary',
    partially_received: 'bg-primary/50',
    received: 'bg-foreground/60',
    cancelled: 'bg-destructive/70',
};

export default function PurchaseOrdersIndex({
    company,
    purchaseOrders,
    groups,
    filters,
    states,
    suppliers,
    productFilter,
    canCreate,
}: Props) {
    const can = useCan();
    const path = `/${company.code}/purchase-orders`;
    const sort = filters.sort ?? '-created';
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: purchaseOrders.current_page }, changes),
        [path, filters, purchaseOrders.current_page],
    );
    const stateLabel = (state: PoState) => states.find((option) => option.value === state)?.label ?? state;

    const columns: Column<PurchaseOrderListRow>[] = [
        {
            key: 'number',
            label: 'Number',
            sort: 'number',
            link: true,
            cell: (order) => <span className="font-mono text-xs font-medium">{order.number}</span>,
        },
        { key: 'supplier', label: 'Supplier', cell: (order) => order.supplier },
        {
            key: 'created',
            label: 'Created',
            sort: 'created',
            className: 'whitespace-nowrap tabular-nums',
            cell: (order) => formatDate(order.createdAt, company.timezone),
        },
        {
            key: 'expected',
            label: 'Expected date',
            sort: 'expected',
            className: 'whitespace-nowrap tabular-nums',
            // A calendar day, not a moment: shown as stored. Red once the PO is late.
            cell: (order) =>
                order.expectedDate === null ? (
                    <span className="text-muted-foreground">Not set</span>
                ) : order.late ? (
                    <span className="text-destructive" title="Late">
                        {formatDate(order.expectedDate, 'UTC')}
                        <span className="sr-only"> Late</span>
                    </span>
                ) : (
                    formatDate(order.expectedDate, 'UTC')
                ),
        },
        {
            key: 'state',
            label: 'State',
            cell: (order) => (
                <span className="inline-flex items-center gap-2 whitespace-nowrap">
                    <span aria-hidden className={cn('size-2 shrink-0 rounded-full', STATE_DOTS[order.state])} />
                    <span className={cn(order.state === 'cancelled' && 'text-muted-foreground')}>
                        {stateLabel(order.state)}
                    </span>
                </span>
            ),
        },
        {
            key: 'total',
            label: 'Total',
            sort: 'total',
            className: 'text-right tabular-nums whitespace-nowrap',
            cell: (order) => formatMoney(order.total, company.currency),
        },
        {
            key: 'createdBy',
            label: 'Created by',
            cell: (order) => order.createdBy ?? <span className="text-muted-foreground">Removed user</span>,
        },
    ];

    const filterDefinitions: FilterDefinition[] = [
        { type: 'select', key: 'state', label: 'State', options: states },
        { type: 'select', key: 'supplier', label: 'Supplier', options: suppliers },
        ...(productFilter
            ? [{ type: 'select' as const, key: 'product', label: 'Product', options: [productFilter] }]
            : []),
        { type: 'select', key: 'to_approve', label: 'To approve', options: [{ value: '1', label: 'Yes' }] },
        { type: 'select', key: 'late', label: 'Late', options: [{ value: '1', label: 'Yes' }] },
        // Only for approvers; kept while it's on (a shared link), so its chip can be cleared.
        ...(can('purchase-orders:approve') || filters.waiting_for_me
            ? [
                  {
                      type: 'select' as const,
                      key: 'waiting_for_me',
                      label: 'Waiting for me',
                      options: [{ value: '1', label: 'Yes' }],
                  },
              ]
            : []),
    ];
    const filtering = Boolean(
        filters.search ||
        filters.state ||
        filters.supplier ||
        filters.product ||
        filters.to_approve ||
        filters.waiting_for_me ||
        filters.late,
    );

    return (
        <ListPage
            title="Purchase orders"
            description="What this company buys from its suppliers, from draft to received."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {canCreate && (
                        <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                            <PlusIcon />
                            New purchase order
                        </Button>
                    )}
                </>
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                groupBy={GROUP_BY}
                searchPlaceholder="Search number or supplier"
            />

            <DataTable
                name="purchase-orders"
                rows={purchaseOrders.data}
                columns={columns}
                href={(order) => recordUrl(path, order.id, { ...filters, page: purchaseOrders.current_page })}
                sort={sort}
                onSort={(column) => change({ sort: nextSort(sort, column) })}
                groups={groups}
                groupOf={(order) => order.groupKey}
                empty={
                    <EmptyState
                        icon={ShoppingCartIcon}
                        title={filtering ? 'No purchase order matches these filters' : 'No purchase orders yet'}
                        description={filtering ? undefined : 'A purchase order lists what you buy from one supplier.'}
                        action={
                            filtering ? (
                                <Button
                                    variant="outline"
                                    onClick={() =>
                                        change({
                                            search: null,
                                            state: null,
                                            supplier: null,
                                            product: null,
                                            to_approve: null,
                                            waiting_for_me: null,
                                            late: null,
                                        })
                                    }
                                >
                                    Clear filters
                                </Button>
                            ) : (
                                canCreate && (
                                    <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                                        <PlusIcon />
                                        New purchase order
                                    </Button>
                                )
                            )
                        }
                    />
                }
            />

            <PageNumbers page={purchaseOrders} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
