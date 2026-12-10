import { Link } from '@inertiajs/react';
import { FolderTreeIcon, PlusIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { useCan } from '@/hooks/use-can';
import { formatCount, visitList } from '@/lib/list-query';
import type { Company } from '@/types';
import type { Column, ListQuery, NumberedPage } from '@/types/list';

interface CategoryRow {
    id: number;
    name: string;
    path: string;
    productCount: number;
    childCount: number;
}

type Filters = {
    search: string | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    categories: NumberedPage<CategoryRow>;
    filters: Filters;
}

const columns: Column<CategoryRow>[] = [
    { key: 'category', label: 'Category', cell: (category) => <span className="font-medium">{category.path}</span> },
    {
        key: 'subcategories',
        label: 'Subcategories',
        className: 'text-right tabular-nums',
        cell: (category) => formatCount(category.childCount),
    },
    {
        key: 'products',
        label: 'Products',
        className: 'text-right tabular-nums',
        cell: (category) => formatCount(category.productCount),
    },
];

export default function CategoriesIndex({ company, categories, filters }: Props) {
    const can = useCan();
    const path = `/${company.code}/categories`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: categories.current_page }, changes),
        [path, filters, categories.current_page],
    );
    const searching = Boolean(filters.search);

    return (
        <ListPage
            title="Categories"
            description="Shared by every company. A category can sit under another one, to any depth."
            action={
                can('categories:create') && (
                    <Button render={<Link href={`${path}/create`} />} nativeButton={false}>
                        <PlusIcon />
                        New category
                    </Button>
                )
            }
        >
            <ListToolbar query={filters} onChange={change} filters={[]} searchPlaceholder="Search categories" />

            <DataTable
                name="categories"
                rows={categories.data}
                columns={columns}
                href={(category) => `${path}/${category.id}`}
                empty={
                    <EmptyState
                        icon={FolderTreeIcon}
                        title={searching ? 'No category matches this search' : 'No categories yet'}
                        action={
                            searching && (
                                <Button variant="outline" onClick={() => change({ search: null })}>
                                    Clear search
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={categories} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
