import { router, useForm } from '@inertiajs/react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { useCan } from '@/hooks/use-can';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, HistoryEntry } from '@/types';
import type { CategoryOption } from '@/types/catalog';

interface CategoryDetail {
    id: number;
    name: string;
    path: string;
    parentId: number | null;
    productCount: number;
    childCount: number;
}

interface Props {
    company: Company;
    category: CategoryDetail | null;
    /** Where the category may go: every category except itself and its subcategories. */
    parents: CategoryOption[];
    history?: HistoryEntry[];
}

interface CategoryData {
    name: string;
    parent_id: number | null;
}

const FORM_ID = 'category-form';

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

export default function CategoryForm({ company, category, parents, history }: Props) {
    const can = useCan();
    const base = `/${company.code}/categories`;
    const title = category ? category.path : 'New category';
    const editable = can(category ? 'categories:edit' : 'categories:create');
    const form = useForm<CategoryData>({
        name: category?.name ?? '',
        parent_id: category?.parentId ?? null,
    });
    useUnsavedChanges(form.isDirty);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        // What was saved is the new starting point, so leaving afterwards doesn't warn.
        const onSuccess = () => form.setDefaults();
        if (category) {
            form.put(`${base}/${category.id}`, { preserveScroll: true, onSuccess });
        } else {
            form.post(base, { onSuccess });
        }
    };

    const options = parents.map((parent) => ({ value: Number(parent.value), label: parent.label }));

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={
                            category &&
                            `${plural(category.childCount, 'subcategory', 'subcategories')} · ${plural(category.productCount, 'product', 'products')}`
                        }
                        actions={
                            <>
                                {category && can('categories:delete') && (
                                    <DeleteCategory base={base} category={category} />
                                )}
                                {editable && (
                                    <Button
                                        type="submit"
                                        form={FORM_ID}
                                        disabled={form.processing || (!!category && !form.isDirty)}
                                    >
                                        {category ? 'Save category' : 'Create category'}
                                    </Button>
                                )}
                            </>
                        }
                    />
                }
                aside={category && <HistoryPanel history={history} timeZone={company.timezone} />}
            >
                <form id={FORM_ID} onSubmit={submit}>
                    <Card>
                        <CardHeader>
                            <CardTitle>Category</CardTitle>
                            <CardDescription>
                                Shared by every company: a change here shows in all of them.
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="grid gap-4 md:grid-cols-2">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={100}
                                    disabled={!editable}
                                    required
                                />
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.parent_id}>
                                <FieldLabel htmlFor="parent_id">Parent category</FieldLabel>
                                <RecordPicker
                                    id="parent_id"
                                    placeholder="None (top level)"
                                    emptyText="No category matches."
                                    options={options}
                                    value={form.data.parent_id}
                                    onChange={(value) => form.setData('parent_id', value)}
                                    invalid={!!form.errors.parent_id}
                                    disabled={!editable}
                                />
                                <FieldDescription>Leave empty for a top-level category.</FieldDescription>
                                <FieldError>{form.errors.parent_id}</FieldError>
                            </Field>
                        </CardContent>
                    </Card>
                </form>
            </RecordPage>
        </AppLayout>
    );
}

function DeleteCategory({ base, category }: { base: string; category: CategoryDetail }) {
    const confirm = useConfirm();
    const inUse = category.childCount > 0 || category.productCount > 0;

    const destroy = async () => {
        const confirmed = await confirm({
            title: `Delete ${category.path}?`,
            description: "It's removed for every company. This can't be undone.",
            confirmLabel: 'Delete category',
            destructive: true,
        });
        if (confirmed) {
            router.delete(`${base}/${category.id}`, { onError: showError });
        }
    };

    return (
        <Button
            type="button"
            variant="destructive"
            onClick={destroy}
            disabled={inUse}
            title={inUse ? 'Move its subcategories and products to another category first.' : undefined}
        >
            Delete category
        </Button>
    );
}
