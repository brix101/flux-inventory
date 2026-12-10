import { Link } from '@inertiajs/react';
import { PlusIcon, RulerIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { UnitRow } from '@/types/catalog';
import type { Column, FilterDefinition, FilterOption, GroupHeader, ListQuery, NumberedPage } from '@/types/list';

import type { UnitCategoryOption } from './Form';

type Filters = {
    search: string | null;
    category: string | number | null;
    group_by: 'unit_category' | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    units: NumberedPage<UnitRow>;
    /** The unit category headers on this page when grouped; empty otherwise. */
    groups: GroupHeader[];
    filters: Filters;
    unitCategories: UnitCategoryOption[];
}

const GROUP_BY: FilterOption[] = [{ value: 'unit_category', label: 'Unit category' }];

export default function UnitsIndex({ company, units, groups, filters, unitCategories }: Props) {
    const can = useCan();
    const path = `/${company.code}/units`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: units.current_page }, changes),
        [path, filters, units.current_page],
    );
    const referenceOf = (unit: UnitRow) =>
        unitCategories.find((category) => category.id === unit.unitCategoryId)?.referenceUnit ?? '';
    const columns: Column<UnitRow>[] = [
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
                    <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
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
                groupBy={GROUP_BY}
                searchPlaceholder="Search units"
            />

            <DataTable
                name="units"
                rows={units.data}
                columns={columns}
                href={(unit) => `${path}/${unit.id}`}
                groups={groups}
                groupOf={(unit) => unit.groupKey}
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

            <PageNumbers page={units} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
