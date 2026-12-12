import {
    ArrowDownToLineIcon,
    ArrowRightLeftIcon,
    EllipsisIcon,
    SlidersHorizontalIcon,
    WarehouseIcon,
} from 'lucide-react';
import { useCallback, useState } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { AdjustDialog } from '@/components/stock/adjust-dialog';
import { ReceiveDialog } from '@/components/stock/receive-dialog';
import { TransferDialog } from '@/components/stock/transfer-dialog';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { useCan } from '@/hooks/use-can';
import { visitList } from '@/lib/list-query';
import { formatMoney } from '@/lib/money';
import { formatQuantity } from '@/lib/quantity';
import type { Company } from '@/types';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';
import type { StockAbilities, StockLocation, StockPreset, StockRow, StockUnit } from '@/types/stock';

type Filters = {
    search: string | null;
    product: number | null;
    warehouse: number | null;
    location: number | null;
    category: number | null;
    empty: '1' | null;
    group_by: 'location' | 'product' | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    levels: NumberedPage<StockRow>;
    /** The group headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: Filters;
    /** The product of `?product=`, for its filter chip. */
    productFilter: FilterOption | null;
    warehouses: FilterOption[];
    /** Every location of the company, active ones first. */
    locations: StockLocation[];
    categories: FilterOption[];
    units: StockUnit[];
    reasons: FilterOption[];
    can: StockAbilities;
}

type Operation = 'receive' | 'adjust' | 'transfer';

const GROUP_BY: FilterOption[] = [
    { value: 'location', label: 'Location' },
    { value: 'product', label: 'Product' },
];

const NO_PRESET: StockPreset = { product: null, locationId: null, unit: null };

export default function StockIndex({
    company,
    levels,
    groups,
    filters,
    productFilter,
    warehouses,
    locations,
    categories,
    units,
    reasons,
    can,
}: Props) {
    const path = `/${company.code}/stock`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: levels.current_page }, changes),
        [path, filters, levels.current_page],
    );
    const [open, setOpen] = useState<{ operation: Operation; preset: StockPreset } | null>(null);
    const start = (operation: Operation, preset: StockPreset = NO_PRESET) => setOpen({ operation, preset });
    const close = () => setOpen(null);
    const active = locations.filter((location) => location.active);
    const anyOperation = can.receive || can.adjust || can.transfer;
    const hasPermission = useCan();

    const columns: Column<StockRow>[] = [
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
        { key: 'location', label: 'Location', cell: (row) => row.location },
        quantityColumn('onHand', 'On hand', (row) => row.onHand),
        quantityColumn('reserved', 'Reserved', (row) => row.reserved),
        quantityColumn('available', 'Available', (row) => row.available),
        { key: 'unit', label: 'Unit', cell: (row) => row.unit },
    ];
    // The value needs `products:edit`, as typing a receipt's price does.
    if (can.setCost) {
        columns.push({
            key: 'value',
            label: 'Value',
            className: 'text-right tabular-nums',
            cell: (row) => (row.value === undefined ? null : formatMoney(row.value, company.currency)),
        });
    }
    if (anyOperation) {
        columns.push({
            key: 'actions',
            label: '',
            className: 'w-10 text-right',
            cell: (row) => {
                const preset: StockPreset = {
                    product: { value: row.productId, label: row.product, description: row.sku },
                    locationId: row.locationId,
                    unit: row.unit,
                };
                // Menu items render in a portal, but React still bubbles their clicks to the row, which would open the
                // product.
                return (
                    <span onClick={(event) => event.stopPropagation()}>
                        <DropdownMenu>
                            <DropdownMenuTrigger
                                render={
                                    <Button variant="ghost" size="icon-sm" aria-label={`Actions for ${row.product}`} />
                                }
                            >
                                <EllipsisIcon />
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end">
                                {can.receive && (
                                    <DropdownMenuItem onClick={() => start('receive', preset)}>
                                        <ArrowDownToLineIcon /> Receive here
                                    </DropdownMenuItem>
                                )}
                                {can.adjust && (
                                    <DropdownMenuItem onClick={() => start('adjust', preset)}>
                                        <SlidersHorizontalIcon /> Adjust
                                    </DropdownMenuItem>
                                )}
                                {can.transfer && (
                                    <DropdownMenuItem onClick={() => start('transfer', preset)}>
                                        <ArrowRightLeftIcon /> Transfer from here
                                    </DropdownMenuItem>
                                )}
                            </DropdownMenuContent>
                        </DropdownMenu>
                    </span>
                );
            },
        });
    }

    const filterDefinitions: FilterDefinition[] = [
        ...(productFilter
            ? [{ type: 'select' as const, key: 'product', label: 'Product', options: [productFilter] }]
            : []),
        { type: 'select', key: 'warehouse', label: 'Warehouse', options: warehouses },
        {
            type: 'select',
            key: 'location',
            label: 'Location',
            options: locations.map((location) => ({
                value: String(location.id),
                label: location.active ? location.name : `${location.name} (archived)`,
            })),
        },
        { type: 'select', key: 'category', label: 'Category', options: categories },
        { type: 'select', key: 'empty', label: 'Include empty', options: [{ value: '1', label: 'Yes' }] },
    ];
    const filtering = Boolean(
        filters.search || filters.product || filters.warehouse || filters.location || filters.category,
    );

    return (
        <ListPage
            title="Stock"
            description="What each location holds, in each product's stock unit."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {can.receive && (
                        <Button variant="outline" onClick={() => start('receive')}>
                            <ArrowDownToLineIcon />
                            Receive
                        </Button>
                    )}
                    {can.adjust && (
                        <Button variant="outline" onClick={() => start('adjust')}>
                            <SlidersHorizontalIcon />
                            Adjust
                        </Button>
                    )}
                    {can.transfer && (
                        <Button variant="outline" onClick={() => start('transfer')}>
                            <ArrowRightLeftIcon />
                            Transfer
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
                searchPlaceholder="Search product name or SKU"
            />

            <DataTable
                name="stock-levels"
                rows={levels.data}
                columns={columns}
                href={(row) => `/${company.code}/products/${row.productId}`}
                groups={groups}
                groupOf={(row) => row.groupKey}
                empty={
                    <EmptyState
                        icon={WarehouseIcon}
                        title={filtering ? 'No stock matches these filters' : 'No stock yet'}
                        description={
                            filtering
                                ? 'Try another search, remove a filter, or include empty rows.'
                                : can.receive
                                  ? 'Receive stock to see it here.'
                                  : hasPermission('purchase-orders:receive')
                                    ? 'Receive a purchase order to see it here.'
                                    : undefined
                        }
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() =>
                                        change({
                                            search: null,
                                            product: null,
                                            warehouse: null,
                                            location: null,
                                            category: null,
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

            <PageNumbers page={levels} onPerPage={(perPage) => change({ per_page: perPage })} />

            {open?.operation === 'receive' && (
                <ReceiveDialog
                    company={company}
                    preset={open.preset}
                    locations={active}
                    units={units}
                    setCost={can.setCost}
                    onClose={close}
                />
            )}
            {open?.operation === 'adjust' && (
                <AdjustDialog
                    company={company}
                    preset={open.preset}
                    locations={active}
                    reasons={reasons}
                    onClose={close}
                />
            )}
            {open?.operation === 'transfer' && (
                <TransferDialog company={company} preset={open.preset} locations={active} onClose={close} />
            )}
        </ListPage>
    );
}

function quantityColumn(key: string, label: string, value: (row: StockRow) => string): Column<StockRow> {
    return { key, label, className: 'text-right tabular-nums', cell: (row) => formatQuantity(value(row)) };
}
