import { Link } from '@inertiajs/react';
import { PackageCheckIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { formatDateTime } from '@/lib/history';
import { nextSort, recordUrl, visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';
import type { ReceiptListFilters, ReceiptListRow } from '@/types/receiving';

interface Props {
    company: Company;
    receipts: NumberedPage<ReceiptListRow>;
    /** The group headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: ReceiptListFilters;
    /** The suppliers of this company's receipts. */
    suppliers: FilterOption[];
    /** Every location of the company, archived ones too. */
    locations: FilterOption[];
    /** The products this company has received, as "[SKU] Name". */
    products: FilterOption[];
}

const GROUP_BY: FilterOption[] = [
    { value: 'supplier', label: 'Supplier' },
    { value: 'location', label: 'Location' },
];

const CLEARED: ListQuery = { search: null, supplier: null, location: null, product: null, from: null, to: null };

/** The options plus `#id` for a value not among them (a link to a product this company never received), so its chip never shows a bare number. */
function withUnknown(options: FilterOption[], value: number | null): FilterOption[] {
    if (value === null) return options;
    const id = String(value);
    return options.some((option) => option.value === id) ? options : [...options, { value: id, label: `#${id}` }];
}

/** Purchase → Receipts: goods received against this company's POs, newest first. Read-only: receipts are made from a PO. */
export default function ReceiptsIndex({ company, receipts, groups, filters, suppliers, locations, products }: Props) {
    const path = `/${company.code}/receipts`;
    const sort = filters.sort ?? '-received';
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: receipts.current_page }, changes),
        [path, filters, receipts.current_page],
    );

    const columns: Column<ReceiptListRow>[] = [
        {
            key: 'number',
            label: 'Number',
            sort: 'number',
            link: true,
            cell: (receipt) => <span className="font-mono text-xs font-medium">{receipt.number}</span>,
        },
        {
            key: 'purchaseOrder',
            label: 'Purchase order',
            className: 'whitespace-nowrap',
            cell: (receipt) => (
                <Link
                    href={`/${company.code}/purchase-orders/${receipt.purchaseOrder.id}`}
                    className="font-mono text-xs underline-offset-4 hover:underline"
                >
                    {receipt.purchaseOrder.number}
                </Link>
            ),
        },
        { key: 'supplier', label: 'Supplier', cell: (receipt) => receipt.supplier },
        {
            key: 'received',
            label: 'Received at',
            sort: 'received',
            className: 'whitespace-nowrap tabular-nums',
            cell: (receipt) => formatDateTime(receipt.receivedAt, company.timezone),
        },
        { key: 'location', label: 'Location', cell: (receipt) => receipt.location },
        {
            key: 'receivedBy',
            label: 'Received by',
            cell: (receipt) => receipt.receivedBy ?? <span className="text-muted-foreground">Removed user</span>,
        },
    ];

    const filterDefinitions: FilterDefinition[] = [
        { type: 'select', key: 'supplier', label: 'Supplier', options: suppliers },
        { type: 'select', key: 'location', label: 'Location', options: locations },
        { type: 'select', key: 'product', label: 'Product', options: withUnknown(products, filters.product) },
        { type: 'date-range', key: 'received', label: 'Received at', fromKey: 'from', toKey: 'to' },
    ];
    const filtering = Boolean(
        filters.search || filters.supplier || filters.location || filters.product || filters.from || filters.to,
    );

    return (
        <ListPage
            title="Receipts"
            description="Goods received against this company's purchase orders."
            action={<ExportButton path={path} filters={filters} />}
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                groupBy={GROUP_BY}
                searchPlaceholder="Search receipt, PO or supplier"
            />

            <DataTable
                name="receipts"
                rows={receipts.data}
                columns={columns}
                href={(receipt) => recordUrl(path, receipt.id, { ...filters, page: receipts.current_page })}
                sort={sort}
                onSort={(column) => change({ sort: nextSort(sort, column) })}
                groups={groups}
                groupOf={(receipt) => receipt.groupKey}
                empty={
                    <EmptyState
                        icon={PackageCheckIcon}
                        title={filtering ? 'No receipt matches these filters' : 'No receipts yet'}
                        description={
                            filtering ? undefined : 'A receipt is saved when goods come in against a purchase order.'
                        }
                        action={
                            filtering && (
                                <Button variant="outline" onClick={() => change(CLEARED)}>
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={receipts} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
