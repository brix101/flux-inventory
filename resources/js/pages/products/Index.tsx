import { Link } from '@inertiajs/react';
import { PackageIcon, PlusIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { ProductImage } from '@/components/product-image';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { nextSort, recordUrl, visitList } from '@/lib/list-query';
import { formatMoney } from '@/lib/money';
import { formatQuantity } from '@/lib/quantity';
import type { Company } from '@/types';
import type { CategoryOption, ProductRow, ProductStatus, ProductType } from '@/types/catalog';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';

type Filters = {
    search: string | null;
    category: number | null;
    type: ProductType | null;
    status: 'active' | 'hidden' | 'archived' | 'all' | null;
    sort: string | null;
    group_by: 'category' | 'type' | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    products: NumberedPage<ProductRow>;
    /** The group headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: Filters;
    categories: CategoryOption[];
    canCreate: boolean;
}

const TYPE_LABELS: Record<ProductType, string> = { stocked: 'Stocked', service: 'Service' };

const GROUP_BY: FilterOption[] = [
    { value: 'category', label: 'Category' },
    { value: 'type', label: 'Type' },
];

const STATUS_BADGES: Record<Exclude<ProductStatus, 'active'>, string> = {
    hidden: 'Hidden here',
    archived: 'Archived',
};

export default function ProductsIndex({ company, products, groups, filters, categories, canCreate }: Props) {
    const can = useCan();
    const path = `/${company.code}/products`;
    const sort = filters.sort ?? 'name';
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: products.current_page }, changes),
        [path, filters, products.current_page],
    );

    const columns: Column<ProductRow>[] = [
        {
            key: 'image',
            label: 'Image',
            className: 'w-12',
            cell: (product) => <ProductImage src={product.imageUrl} alt="" className="size-8" loading="lazy" />,
        },
        {
            key: 'name',
            label: 'Name',
            sort: 'name',
            link: true,
            cell: (product) => (
                <span className="flex items-center gap-2">
                    <span className="font-medium">{product.name}</span>
                    {product.status !== 'active' && <Badge variant="outline">{STATUS_BADGES[product.status]}</Badge>}
                </span>
            ),
        },
        { key: 'sku', label: 'SKU', sort: 'sku', className: 'font-mono text-xs', cell: (product) => product.sku },
        {
            key: 'category',
            label: 'Category',
            cell: (product) => product.categoryPath ?? <span className="text-muted-foreground">None</span>,
        },
        { key: 'type', label: 'Type', cell: (product) => TYPE_LABELS[product.type] },
        { key: 'unit', label: 'Stock unit', cell: (product) => product.stockUnit },
        {
            key: 'price',
            label: 'Sale price',
            sort: 'price',
            className: 'text-right tabular-nums',
            cell: (product) =>
                product.salePrice === null ? (
                    <span className="text-muted-foreground">No price</span>
                ) : (
                    <span className="inline-flex items-baseline gap-2">
                        {product.priceSource === 'shared' && (
                            <span
                                className="text-xs text-muted-foreground"
                                title="The shared price: this company sets none of its own"
                            >
                                Shared
                            </span>
                        )}
                        {formatMoney(product.salePrice, company.currency, 4)}
                    </span>
                ),
        },
        {
            key: 'barcode',
            label: 'Barcode',
            className: 'font-mono text-xs',
            hiddenByDefault: true,
            cell: (product) => product.barcode ?? '',
        },
        { key: 'owner', label: 'Owner', hiddenByDefault: true, cell: (product) => product.owner },
        {
            key: 'reorderLevel',
            label: 'Reorder level',
            className: 'text-right tabular-nums',
            hiddenByDefault: true,
            cell: (product) => (product.reorderLevel === null ? '' : formatQuantity(product.reorderLevel)),
        },
    ];
    // Offered by permission, so it's there on an empty page too; the server sends the value only
    // with `products:edit`.
    if (can('products:edit')) {
        columns.push({
            key: 'averageCost',
            label: 'Average cost',
            className: 'text-right tabular-nums',
            hiddenByDefault: true,
            cell: (product) =>
                product.averageCost === undefined ? '' : formatMoney(product.averageCost, company.currency, 4),
        });
    }

    const filterDefinitions: FilterDefinition[] = [
        { type: 'select', key: 'category', label: 'Category', options: categories },
        {
            type: 'select',
            key: 'type',
            label: 'Type',
            options: [
                { value: 'stocked', label: 'Stocked' },
                { value: 'service', label: 'Service' },
            ],
        },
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
    const filtering = Boolean(filters.search || filters.category || filters.type || filters.status);

    return (
        <ListPage
            title="Products"
            description="The catalog every company shares. Prices are this company's own, or the shared price in its currency."
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {canCreate && (
                        <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                            <PlusIcon />
                            New product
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
                searchPlaceholder="Search name, SKU or barcode"
            />

            <DataTable
                name="products"
                rows={products.data}
                columns={columns}
                href={(product) => recordUrl(path, product.id, { ...filters, page: products.current_page })}
                sort={sort}
                onSort={(column) => change({ sort: nextSort(sort, column) })}
                groups={groups}
                groupOf={(product) => product.groupKey}
                empty={
                    <EmptyState
                        icon={PackageIcon}
                        title={filtering ? 'No product matches these filters' : 'No products yet'}
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() => change({ search: null, category: null, type: null, status: null })}
                                >
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={products} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
