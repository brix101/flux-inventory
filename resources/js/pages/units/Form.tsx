import { useForm } from '@inertiajs/react';
import { Trash2Icon } from 'lucide-react';
import { toast } from 'sonner';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { acceptsDecimal } from '@/components/fields/decimal';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenDelete, type RecordMenuItem } from '@/components/record/record-menu';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupInput, InputGroupText } from '@/components/ui/input-group';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useOnePartSave } from '@/hooks/use-record-save';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, HistoryEntry } from '@/types';
import type { UnitOption } from '@/types/catalog';

export interface UnitCategoryOption {
    id: number;
    name: string;
    referenceUnit: string;
}

interface Props {
    company: Company;
    unit: UnitOption | null;
    /** Whether products or company settings use the unit: then its factor and category are fixed. */
    inUse: boolean;
    unitCategories: UnitCategoryOption[];
    history?: HistoryEntry[];
}

interface UnitData {
    name: string;
    unit_category_id: number;
    factor: string;
}

/** `NUMERIC(14,6)`: a factor such as 0.001 (g in kg) or 3.785 (a gallon in litres). */
const FACTOR_SCALE = 6;

export default function UnitForm(props: Props) {
    const { unit } = props;
    const title = unit ? unit.name : 'New unit';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            {/* A new form state per unit: after creating, the page opens on the saved unit. */}
            <UnitRecord key={unit?.id ?? 'new'} {...props} title={title} />
        </AppLayout>
    );
}

function UnitRecord({ company, unit, inUse, unitCategories, history, title }: Props & { title: string }) {
    const can = useCan();
    const confirm = useConfirm();
    const base = `/${company.code}/units`;
    const editable = can('catalog:edit') && !unit?.isReference;
    const form = useForm<UnitData>({
        name: unit?.name ?? '',
        unit_category_id: unit?.unitCategoryId ?? unitCategories[0]?.id ?? 0,
        factor: unit?.factor ?? '',
    });

    const reference = unitCategories.find((category) => category.id === form.data.unit_category_id);

    const { record, save, submit } = useOnePartSave(form, {
        editable,
        createUrl: base,
        updateUrl: unit && `${base}/${unit.id}`,
        onError: showUnitError,
    });

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={describe(unit, inUse)}
                    actions={
                        <>
                            {editable && (
                                <SaveActions
                                    isNew={!unit}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {unit && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[editable && deleteItem(confirm, `${base}/${unit.id}`, unit, inUse)]}
                                />
                            )}
                        </>
                    }
                />
            }
            aside={unit && <HistoryPanel history={history} timeZone={company.timezone} />}
        >
            <Card className={RECORD_CARD}>
                <CardHeader className={RECORD_CARD_HEADER}>
                    <CardTitle className="flex flex-wrap items-center gap-2">
                        Unit
                        <UnsavedBadge show={form.isDirty} />
                    </CardTitle>
                    <CardDescription>Shared by every company: a change here shows in all of them.</CardDescription>
                </CardHeader>
                <form onSubmit={submit}>
                    <fieldset disabled={!editable || record.running} className="contents">
                        <CardContent className="grid gap-4 md:grid-cols-3">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={50}
                                    required
                                />
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.unit_category_id}>
                                <FieldLabel htmlFor="unit_category_id">Category</FieldLabel>
                                <NativeSelect
                                    id="unit_category_id"
                                    value={form.data.unit_category_id}
                                    onChange={(event) => form.setData('unit_category_id', Number(event.target.value))}
                                    disabled={inUse}
                                >
                                    {unitCategories.map((category) => (
                                        <NativeSelectOption key={category.id} value={category.id}>
                                            {category.name}
                                        </NativeSelectOption>
                                    ))}
                                </NativeSelect>
                                <FieldError>{form.errors.unit_category_id}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.factor}>
                                <FieldLabel htmlFor="factor">Equals</FieldLabel>
                                <InputGroup>
                                    <InputGroupInput
                                        id="factor"
                                        type="text"
                                        inputMode="decimal"
                                        autoComplete="off"
                                        className="text-right tabular-nums"
                                        value={form.data.factor}
                                        onChange={(event) => {
                                            if (acceptsDecimal(event.target.value, FACTOR_SCALE)) {
                                                form.setData('factor', event.target.value);
                                            }
                                        }}
                                        aria-invalid={!!form.errors.factor || undefined}
                                        disabled={inUse}
                                        required
                                    />
                                    <InputGroupAddon align="inline-end">
                                        <InputGroupText>{reference?.referenceUnit}</InputGroupText>
                                    </InputGroupAddon>
                                </InputGroup>
                                <FieldDescription>
                                    How many {reference?.referenceUnit ?? 'reference units'} one{' '}
                                    {form.data.name || 'unit'} holds, up to 6 decimals.
                                </FieldDescription>
                                <FieldError>{form.errors.factor}</FieldError>
                            </Field>
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
            </Card>
        </RecordPage>
    );
}

function describe(unit: UnitOption | null, inUse: boolean): string | undefined {
    if (unit?.isReference) {
        return `The reference unit of ${unit.unitCategoryName}: it can't be changed or deleted.`;
    }
    if (inUse) {
        return 'Products use this unit, so only its name can change. Make a new unit for another factor.';
    }
    return undefined;
}

/** Errors on the record itself (not a field) have no field to sit next to, so they show as a toast. */
function showUnitError(errors: Record<string, string>) {
    if (errors.unit) {
        toast.error(errors.unit);
    }
}

/** Delete, in the record menu: off, with the reason, while products use the unit. */
function deleteItem(confirm: Confirm, url: string, unit: UnitOption, inUse: boolean): RecordMenuItem {
    return {
        key: 'delete',
        label: 'Delete',
        icon: Trash2Icon,
        variant: 'destructive',
        disabled: inUse,
        hint: inUse ? 'Products use this unit, so it can’t be deleted.' : undefined,
        onSelect: confirmThenDelete(confirm, url, {
            title: `Delete ${unit.name}?`,
            description: "It's removed for every company. This can't be undone.",
            confirmLabel: 'Delete',
            destructive: true,
        }),
    };
}
