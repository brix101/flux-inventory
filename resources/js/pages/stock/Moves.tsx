import { Link } from '@inertiajs/react';
import { HistoryIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { formatDateTime } from '@/lib/history';
import { productRecordFilter } from '@/lib/list-filters';
import { visitList } from '@/lib/list-query';
import { formatMoney } from '@/lib/money';
import { formatQuantity } from '@/lib/quantity';
import type { Company } from '@/types';
import type { Column, FilterDefinition, FilterOption, ListQuery, NumberedPage } from '@/types/list';
import type { AdjustmentReason, MoveKind, MoveRow } from '@/types/stock';

type Filters = {
    search: string | null;
    product: number | null;
    location: number | null;
    kind: MoveKind | null;
    reason: AdjustmentReason | null;
    from: string | null;
    to: string | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    moves: NumberedPage<MoveRow>;
    filters: Filters;
    /** The product of `?product=` as "[SKU] Name" (`#id` for a missing one), for its chip. */
    productFilter: FilterOption | null;
    /** Whether the rows carry their unit cost (`products:edit`). */
    canSeeCost: boolean;
    /** Every location of the company, archived ones too. */
    locations: FilterOption[];
    kinds: FilterOption[];
    reasons: FilterOption[];
}

export default function StockMoves({
    company,
    moves,
    filters,
    productFilter,
    canSeeCost,
    locations,
    kinds,
    reasons,
}: Props) {
    const can = useCan();
    const path = `/${company.code}/stock/moves`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: moves.current_page }, changes),
        [path, filters, moves.current_page],
    );
    const label = (options: FilterOption[], value: string | null) =>
        options.find((option) => option.value === value)?.label ?? value;

    const columns: Column<MoveRow>[] = [
        {
            key: 'date',
            label: 'Date',
            className: 'whitespace-nowrap tabular-nums',
            cell: (row) => formatDateTime(row.createdAt, company.timezone),
        },
        {
            key: 'product',
            label: 'Product',
            link: true,
            cell: (row) => (
                <span className="grid leading-tight">
                    <span className="font-medium">{row.product}</span>
                    <span className="font-mono text-xs text-muted-foreground">{row.sku}</span>
                </span>
            ),
        },
        { key: 'from', label: 'From', cell: (row) => row.from ?? <Outside /> },
        { key: 'to', label: 'To', cell: (row) => row.to ?? <Outside /> },
        {
            key: 'quantity',
            label: 'Quantity',
            className: 'text-right tabular-nums whitespace-nowrap',
            cell: (row) => `${formatQuantity(row.quantity)} ${row.unit}`,
        },
        { key: 'kind', label: 'Kind', cell: (row) => <Badge variant="outline">{label(kinds, row.kind)}</Badge> },
        {
            key: 'reason',
            label: 'Reason',
            cell: (row) => (
                <span className="grid leading-tight">
                    <span>{row.reason ? label(reasons, row.reason) : null}</span>
                    {row.note && <span className="text-xs text-muted-foreground">{row.note}</span>}
                </span>
            ),
        },
        {
            key: 'by',
            label: 'By',
            cell: (row) => row.userName ?? <span className="text-muted-foreground">System</span>,
        },
        {
            key: 'document',
            label: 'Document',
            className: 'whitespace-nowrap',
            cell: (row) =>
                row.documentUrl ? (
                    <Link href={row.documentUrl} className="font-mono text-xs underline-offset-4 hover:underline">
                        {row.document}
                    </Link>
                ) : (
                    row.document && <span className="font-mono text-xs">{row.document}</span>
                ),
        },
    ];
    if (canSeeCost) {
        columns.push({
            key: 'unitCost',
            label: 'Unit cost',
            className: 'text-right tabular-nums',
            cell: (row) => (row.unitCost === undefined ? null : formatMoney(row.unitCost, company.currency, 4)),
        });
    }

    const filterDefinitions: FilterDefinition[] = [
        ...productRecordFilter(company.code, productFilter, can('products:view')),
        { type: 'select', key: 'location', label: 'Location', options: locations },
        { type: 'select', key: 'kind', label: 'Kind', options: kinds },
        { type: 'select', key: 'reason', label: 'Reason', options: reasons },
        { type: 'date-range', key: 'date', label: 'Date', fromKey: 'from', toKey: 'to' },
    ];
    const filtering = Boolean(
        filters.search ||
        filters.product ||
        filters.location ||
        filters.kind ||
        filters.reason ||
        filters.from ||
        filters.to,
    );

    return (
        <ListPage
            title="Moves"
            description="Every change to this company's stock, newest first."
            action={<ExportButton path={path} filters={filters} />}
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                searchPlaceholder="Search product, SKU or note"
            />

            <DataTable
                name="stock-moves"
                rows={moves.data}
                columns={columns}
                href={(row) => `/${company.code}/products/${row.productId}`}
                empty={
                    <EmptyState
                        icon={HistoryIcon}
                        title={filtering ? 'No move matches these filters' : 'No stock moves yet'}
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() =>
                                        change({
                                            search: null,
                                            product: null,
                                            location: null,
                                            kind: null,
                                            reason: null,
                                            from: null,
                                            to: null,
                                        })
                                    }
                                >
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={moves} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}

/** An end outside the company's stock: where a receipt came from, or where an adjustment out went. */
function Outside() {
    return <span className="text-muted-foreground">—</span>;
}
