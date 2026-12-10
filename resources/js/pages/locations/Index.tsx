import { Link } from '@inertiajs/react';
import { MapPinIcon, PlusIcon, WarehouseIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { formatCount, visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { Column, FilterDefinition, GroupHeader, ListQuery, NumberedPage } from '@/types/list';
import type { LocationRow, WarehouseOption } from '@/types/locations';

type Filters = {
    search: string | null;
    warehouse: string | number | null;
    status: 'active' | 'archived' | 'all' | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    locations: NumberedPage<LocationRow>;
    /** The warehouse headers on this page, with their location counts across every page. */
    groups: GroupHeader[];
    /** Every warehouse of the company, archived ones too, including those with no locations. */
    warehouses: WarehouseOption[];
    filters: Filters;
}

export default function LocationsIndex({ company, locations, groups, warehouses, filters }: Props) {
    const can = useCan();
    const path = `/${company.code}/locations`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: locations.current_page }, changes),
        [path, filters, locations.current_page],
    );
    const columns: Column<LocationRow>[] = [
        {
            key: 'location',
            label: 'Location',
            cell: (location) => (
                <span className="flex items-center gap-2">
                    <span className="font-medium">{location.fullName}</span>
                    {location.isMain && <Badge variant="outline">Main</Badge>}
                    {!location.active && <Badge variant="outline">Archived</Badge>}
                </span>
            ),
        },
        // The server sends the counts only with this permission.
        ...(can('stock-levels:view')
            ? [
                  {
                      key: 'products',
                      label: 'Products in stock',
                      className: 'text-right tabular-nums',
                      cell: (location: LocationRow) => formatCount(location.productCount ?? 0),
                  },
              ]
            : []),
    ];
    const filterDefinitions: FilterDefinition[] = [
        {
            type: 'select',
            key: 'warehouse',
            label: 'Warehouse',
            options: warehouses.map((warehouse) => ({
                value: String(warehouse.id),
                label: `${warehouse.name} (${warehouse.code})`,
            })),
        },
        {
            type: 'select',
            key: 'status',
            label: 'Status',
            options: [
                { value: 'active', label: 'Active' },
                { value: 'archived', label: 'Archived' },
                { value: 'all', label: 'All' },
            ],
        },
    ];
    const filtering = Boolean(filters.search || filters.warehouse || filters.status);
    // Archived warehouses show only when the list shows archived locations.
    const shownWarehouses = warehouses.filter((warehouse) =>
        filters.status === 'archived' ? !warehouse.active : filters.status === 'all' || warehouse.active,
    );

    return (
        <ListPage
            title="Locations"
            description="This company's warehouses and the places in them that hold stock."
            action={
                can('locations:create') && (
                    <>
                        <Button
                            variant="outline"
                            render={<Link href={`/${company.code}/warehouses/create`} />}
                            nativeButton={false}
                        >
                            <WarehouseIcon />
                            New warehouse
                        </Button>
                        <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                            <PlusIcon />
                            New location
                        </Button>
                    </>
                )
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                searchPlaceholder="Search locations"
            />

            {shownWarehouses.length > 0 && (
                <nav aria-label="Warehouses" className="flex flex-wrap items-center gap-2 text-sm">
                    <span className="text-muted-foreground">Warehouses:</span>
                    {shownWarehouses.map((warehouse) => (
                        <Link
                            key={warehouse.id}
                            href={`/${company.code}/warehouses/${warehouse.id}`}
                            className="inline-flex h-7 items-center gap-1.5 rounded-md border px-2 transition-colors hover:bg-muted"
                        >
                            <WarehouseIcon className="size-3.5 text-muted-foreground" />
                            {warehouse.name} ({warehouse.code})
                            <span className="text-muted-foreground tabular-nums">
                                {warehouse.active ? formatCount(warehouse.locationCount) : 'archived'}
                            </span>
                        </Link>
                    ))}
                </nav>
            )}

            <DataTable
                name="locations"
                rows={locations.data}
                columns={columns}
                href={(location) => `${path}/${location.id}`}
                groups={groups}
                groupOf={(location) => location.groupKey}
                empty={
                    <EmptyState
                        icon={MapPinIcon}
                        title={filtering ? 'No location matches these filters' : 'No locations yet'}
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() => change({ search: null, warehouse: null, status: null })}
                                >
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={locations} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
