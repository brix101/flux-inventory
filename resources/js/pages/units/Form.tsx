import { router, useForm } from '@inertiajs/react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { acceptsDecimal } from '@/components/fields/decimal';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupInput, InputGroupText } from '@/components/ui/input-group';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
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

const FORM_ID = 'unit-form';

/** `NUMERIC(14,6)`: a factor such as 0.001 (g in kg) or 3.785 (a gallon in litres). */
const FACTOR_SCALE = 6;

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

export default function UnitForm({ company, unit, inUse, unitCategories, history }: Props) {
    const can = useCan();
    const base = `/${company.code}/units`;
    const title = unit ? unit.name : 'New unit';
    const editable = can('catalog:edit') && !unit?.isReference;
    const meaningFixed = !editable || inUse;
    const form = useForm<UnitData>({
        name: unit?.name ?? '',
        unit_category_id: unit?.unitCategoryId ?? unitCategories[0]?.id ?? 0,
        factor: unit?.factor ?? '',
    });
    useUnsavedChanges(form.isDirty);

    const reference = unitCategories.find((category) => category.id === form.data.unit_category_id);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        // What was saved is the new starting point, so leaving afterwards doesn't warn.
        const onSuccess = () => form.setDefaults();
        if (unit) {
            form.put(`${base}/${unit.id}`, { preserveScroll: true, onSuccess, onError: showUnitError });
        } else {
            form.post(base, { onSuccess });
        }
    };

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={describe(unit, inUse)}
                        actions={
                            <>
                                {unit && editable && <DeleteUnit base={base} unit={unit} inUse={inUse} />}
                                {editable && (
                                    <Button
                                        type="submit"
                                        form={FORM_ID}
                                        disabled={form.processing || (!!unit && !form.isDirty)}
                                    >
                                        {unit ? 'Save unit' : 'Create unit'}
                                    </Button>
                                )}
                            </>
                        }
                    />
                }
                aside={unit && <HistoryPanel history={history} timeZone={company.timezone} />}
            >
                <form id={FORM_ID} onSubmit={submit}>
                    <Card>
                        <CardHeader>
                            <CardTitle>Unit</CardTitle>
                            <CardDescription>
                                Shared by every company: a change here shows in all of them.
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="grid gap-4 md:grid-cols-3">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={50}
                                    disabled={!editable}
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
                                    disabled={meaningFixed}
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
                                        disabled={meaningFixed}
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
                    </Card>
                </form>
            </RecordPage>
        </AppLayout>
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

function DeleteUnit({ base, unit, inUse }: { base: string; unit: UnitOption; inUse: boolean }) {
    const confirm = useConfirm();

    const destroy = async () => {
        const confirmed = await confirm({
            title: `Delete ${unit.name}?`,
            description: "It's removed for every company. This can't be undone.",
            confirmLabel: 'Delete unit',
            destructive: true,
        });
        if (confirmed) {
            router.delete(`${base}/${unit.id}`, { onError: showError });
        }
    };

    return (
        <Button
            type="button"
            variant="destructive"
            onClick={destroy}
            disabled={inUse}
            title={inUse ? 'Products use this unit, so it can’t be deleted.' : undefined}
        >
            Delete unit
        </Button>
    );
}
