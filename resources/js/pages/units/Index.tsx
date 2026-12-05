import { Link } from '@inertiajs/react';
import { PlusIcon, RulerIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { Pagination } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { UnitOption } from '@/types/catalog';
import type { Column, FilterDefinition, ListQuery, SimplePage } from '@/types/list';

import type { UnitCategoryOption } from './Form';

type Filters = {
    search: string | null;
    category: string | number | null;
};

interface Props {
    company: Company;
    units: SimplePage<UnitOption>;
    filters: Filters;
    unitCategories: UnitCategoryOption[];
}

export default function UnitsIndex({ company, units, filters, unitCategories }: Props) {
    const can = useCan();
    const path = `/${company.code}/units`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: units.current_page }, changes),
        [path, filters, units.current_page],
    );
    const referenceOf = (unit: UnitOption) =>
        unitCategories.find((category) => category.id === unit.unitCategoryId)?.referenceUnit ?? '';
    const columns: Column<UnitOption>[] = [
        {
            key: 'unit',
            label: 'Unit',
            cell: (unit) => (
                <span className="flex items-center gap-2">
                    <span className="font-medium">{unit.name}</span>
                    {unit.isReference && <Badge variant="outline">Reference</Badge>}
                </span>
            ),
        },
        { key: 'category', label: 'Category', cell: (unit) => unit.unitCategoryName },
        {
            key: 'factor',
            label: 'Equals',
            className: 'text-right tabular-nums',
            cell: (unit) => `${unit.factor} ${referenceOf(unit)}`,
        },
    ];
    const filterDefinitions: FilterDefinition[] = [
        {
            type: 'select',
            key: 'category',
            label: 'Category',
            options: unitCategories.map((category) => ({ value: String(category.id), label: category.name })),
        },
    ];
    const filtering = Boolean(filters.search || filters.category);

    return (
        <ListPage
            title="Units of measure"
            description="Shared by every company. Each unit is a number of its category's reference unit."
            action={
                can('catalog:edit') && (
                    <Button render={<Link href={`${path}/create`} />}>
                        <PlusIcon />
                        New unit
                    </Button>
                )
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                searchPlaceholder="Search units"
            />

            <DataTable
                rows={units.data}
                columns={columns}
                href={(unit) => `${path}/${unit.id}`}
                empty={
                    <EmptyState
                        icon={RulerIcon}
                        title={filtering ? 'No unit matches these filters' : 'No units yet'}
                        action={
                            filtering && (
                                <Button variant="outline" onClick={() => change({ search: null, category: null })}>
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <Pagination prev={units.prev_page_url} next={units.next_page_url} />
        </ListPage>
    );
}
