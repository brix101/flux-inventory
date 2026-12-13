import { Link } from '@inertiajs/react';
import { ClipboardListIcon, PlusIcon } from 'lucide-react';
import { Fragment, useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { formatDate } from '@/lib/history';
import { productRecordFilter } from '@/lib/list-filters';
import { nextSort, recordUrl, visitList } from '@/lib/list-query';
import { clearedRequisitionFilters, REQUISITION_STATE_DOTS, requisitionListFiltered } from '@/lib/requisition-list';
import { cn } from '@/lib/utils';
import type { Company } from '@/types';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';
import type { RequisitionListFilters, RequisitionListRow, RequisitionState } from '@/types/requisitions';

interface Props {
    company: Company;
    requisitions: NumberedPage<RequisitionListRow>;
    /** The group headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: RequisitionListFilters;
    /** Every state, in workflow order. */
    states: FilterOption[];
    /** The product of `?product=` as "[SKU] Name" (`#id` for a missing one), for its chip. */
    productFilter: FilterOption | null;
    canCreate: boolean;
}

const GROUP_BY: FilterOption[] = [{ value: 'state', label: 'State' }];

const YES: FilterOption[] = [{ value: '1', label: 'Yes' }];

/** Purchase → Requisitions: this company's requests for stock, newest first. */
export default function RequisitionsIndex({
    company,
    requisitions,
    groups,
    filters,
    states,
    productFilter,
    canCreate,
}: Props) {
    const can = useCan();
    const path = `/${company.code}/requisitions`;
    const sort = filters.sort ?? '-created';
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: requisitions.current_page }, changes),
        [path, filters, requisitions.current_page],
    );
    const stateLabel = (state: RequisitionState) => states.find((option) => option.value === state)?.label ?? state;

    const columns: Column<RequisitionListRow>[] = [
        {
            key: 'number',
            label: 'Number',
            sort: 'number',
            link: true,
            cell: (requisition) => <span className="font-mono text-xs font-medium">{requisition.number}</span>,
        },
        {
            key: 'state',
            label: 'State',
            cell: (requisition) => (
                <span className="inline-flex items-center gap-2 whitespace-nowrap">
                    <span
                        aria-hidden
                        className={cn('size-2 shrink-0 rounded-full', REQUISITION_STATE_DOTS[requisition.state])}
                    />
                    <span className={cn(requisition.state === 'cancelled' && 'text-muted-foreground')}>
                        {stateLabel(requisition.state)}
                    </span>
                </span>
            ),
        },
        {
            key: 'needed',
            label: 'Needed by',
            sort: 'needed',
            className: 'whitespace-nowrap tabular-nums',
            // A calendar day, not a moment: shown as stored.
            cell: (requisition) =>
                requisition.neededBy === null ? (
                    <span className="text-muted-foreground">Not set</span>
                ) : (
                    formatDate(requisition.neededBy, 'UTC')
                ),
        },
        {
            key: 'purpose',
            label: 'Purpose',
            // On the text, not the cell: browsers ignore max-width on table cells.
            cell: (requisition) =>
                requisition.reason && (
                    <span className="block max-w-72 truncate" title={requisition.reason}>
                        {requisition.reason}
                    </span>
                ),
        },
        {
            key: 'lines',
            label: 'Lines',
            className: 'text-right tabular-nums',
            cell: (requisition) => requisition.lines,
        },
        // Offered by permission, so the column chooser shows it on an empty page too.
        ...(can('purchase-orders:view')
            ? [
                  {
                      key: 'purchaseOrders',
                      label: 'Purchase orders',
                      className: 'whitespace-nowrap',
                      cell: (requisition: RequisitionListRow) =>
                          requisition.purchaseOrders?.map((order, index) => (
                              <Fragment key={order.id}>
                                  {index > 0 && ', '}
                                  <Link
                                      href={`/${company.code}/purchase-orders/${order.id}`}
                                      className="font-mono text-xs underline-offset-4 hover:underline"
                                  >
                                      {order.number}
                                  </Link>
                              </Fragment>
                          )),
                  },
              ]
            : []),
        {
            key: 'createdBy',
            label: 'Created by',
            cell: (requisition) => requisition.createdBy ?? <span className="text-muted-foreground">Removed user</span>,
        },
        {
            key: 'created',
            label: 'Created',
            sort: 'created',
            className: 'whitespace-nowrap tabular-nums',
            cell: (requisition) => formatDate(requisition.createdAt, company.timezone),
        },
    ];

    const filterDefinitions: FilterDefinition[] = [
        { type: 'select', key: 'state', label: 'State', options: states },
        ...productRecordFilter(company.code, productFilter, can('products:view')),
        { type: 'date-range', key: 'needed', label: 'Needed by', fromKey: 'from', toKey: 'to' },
        { type: 'select', key: 'to_approve', label: 'To approve', options: YES },
        // Only for approvers; kept while it's on (a shared link), so its chip can be cleared.
        ...(can('requisitions:approve') || filters.waiting_for_me
            ? [{ type: 'select' as const, key: 'waiting_for_me', label: 'Waiting for me', options: YES }]
            : []),
    ];
    const filtering = requisitionListFiltered(filters);
    const newButton = canCreate && (
        <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
            <PlusIcon />
            New requisition
        </Button>
    );

    return (
        <ListPage
            title="Requisitions"
            description="Requests for stock, approved and then turned into purchase orders."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {newButton}
                </>
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                groupBy={GROUP_BY}
                searchPlaceholder="Search number"
            />

            <DataTable
                name="requisitions"
                rows={requisitions.data}
                columns={columns}
                href={(requisition) => recordUrl(path, requisition.id, { ...filters, page: requisitions.current_page })}
                sort={sort}
                onSort={(column) => change({ sort: nextSort(sort, column) })}
                groups={groups}
                groupOf={(requisition) => requisition.groupKey}
                empty={
                    <EmptyState
                        icon={ClipboardListIcon}
                        title={filtering ? 'No requisition matches these filters' : 'No requisitions yet'}
                        description={
                            filtering
                                ? undefined
                                : 'A requisition asks for stock; once approved it becomes purchase orders.'
                        }
                        action={
                            filtering ? (
                                <Button variant="outline" onClick={() => change(clearedRequisitionFilters())}>
                                    Clear filters
                                </Button>
                            ) : (
                                newButton
                            )
                        }
                    />
                }
            />

            <PageNumbers page={requisitions} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
