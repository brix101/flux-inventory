import { useForm } from '@inertiajs/react';
import { Trash2Icon } from 'lucide-react';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenDelete, type RecordMenuItem } from '@/components/record/record-menu';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { useCan } from '@/hooks/use-can';
import { useOnePartSave } from '@/hooks/use-record-save';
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

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

export default function CategoryForm(props: Props) {
    const { category } = props;
    const title = category ? category.path : 'New category';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            {/* A new form state per category: after creating, the page opens on the saved category. */}
            <CategoryRecord key={category?.id ?? 'new'} {...props} title={title} />
        </AppLayout>
    );
}

function CategoryRecord({ company, category, parents, history, title }: Props & { title: string }) {
    const can = useCan();
    const confirm = useConfirm();
    const base = `/${company.code}/categories`;
    const editable = can(category ? 'categories:edit' : 'categories:create');
    const form = useForm<CategoryData>({
        name: category?.name ?? '',
        parent_id: category?.parentId ?? null,
    });

    const { record, save, submit } = useOnePartSave(form, {
        editable,
        createUrl: base,
        updateUrl: category && `${base}/${category.id}`,
    });

    const options = parents.map((parent) => ({ value: Number(parent.value), label: parent.label }));
    const locked = !editable || record.running;

    return (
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
                            {editable && (
                                <SaveActions
                                    isNew={!category}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {category && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[
                                        can('categories:delete') &&
                                            deleteItem(confirm, `${base}/${category.id}`, category),
                                    ]}
                                />
                            )}
                        </>
                    }
                />
            }
            aside={category && <HistoryPanel history={history} timeZone={company.timezone} />}
        >
            <Card className={RECORD_CARD}>
                <CardHeader className={RECORD_CARD_HEADER}>
                    <CardTitle className="flex flex-wrap items-center gap-2">
                        Category
                        <UnsavedBadge show={form.isDirty} />
                    </CardTitle>
                    <CardDescription>Shared by every company: a change here shows in all of them.</CardDescription>
                </CardHeader>
                <form onSubmit={submit}>
                    <fieldset disabled={locked} className="contents">
                        <CardContent className="grid gap-4 md:grid-cols-2">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={100}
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
                                    disabled={locked}
                                />
                                <FieldDescription>Leave empty for a top-level category.</FieldDescription>
                                <FieldError>{form.errors.parent_id}</FieldError>
                            </Field>
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
            </Card>
        </RecordPage>
    );
}

/** Delete, in the record menu: off, with the reason, while the category is in use. */
function deleteItem(confirm: Confirm, url: string, category: CategoryDetail): RecordMenuItem {
    const inUse = category.childCount > 0 || category.productCount > 0;

    return {
        key: 'delete',
        label: 'Delete',
        icon: Trash2Icon,
        variant: 'destructive',
        disabled: inUse,
        hint: inUse ? 'Move its subcategories and products to another category first.' : undefined,
        onSelect: confirmThenDelete(confirm, url, {
            title: `Delete ${category.path}?`,
            description: "It's removed for every company. This can't be undone.",
            confirmLabel: 'Delete',
            destructive: true,
        }),
    };
}
