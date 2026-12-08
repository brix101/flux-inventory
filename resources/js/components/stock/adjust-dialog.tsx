import { useForm } from '@inertiajs/react';
import { MinusIcon, PlusIcon } from 'lucide-react';

import { QuantityInput } from '@/components/fields/quantity-input';
import {
    LocationField,
    NoteField,
    ProductField,
    QUANTITY_MAX_LENGTH,
    mainLocationId,
    stockUnitOf,
    useStockProduct,
} from '@/components/stock/stock-fields';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import type { Company } from '@/types';
import type { FilterOption } from '@/types/list';
import type { AdjustmentReason, StockLocation, StockPreset } from '@/types/stock';

interface Props {
    company: Company;
    preset: StockPreset;
    locations: StockLocation[];
    reasons: FilterOption[];
    onClose: () => void;
}

type Direction = 'add' | 'remove';

interface AdjustmentData {
    product_id: number | null;
    location_id: number | null;
    direction: Direction;
    quantity: string;
    reason: AdjustmentReason | '';
    note: string;
}

/** Add or remove stock of one product at a location, in its stock unit, with a reason. Mount it only while open. */
export function AdjustDialog({ company, preset, locations, reasons, onClose }: Props) {
    const form = useForm<AdjustmentData>({
        product_id: preset.product?.value ?? null,
        location_id: preset.locationId ?? mainLocationId(locations),
        direction: 'remove',
        quantity: '',
        reason: '',
        note: '',
    });
    const product = useStockProduct(company.code, form.data.product_id);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({
            ...data,
            reason: data.reason === '' ? null : data.reason,
            note: data.note.trim() === '' ? null : data.note,
        }));
        form.post(`/${company.code}/stock/adjustments`, { preserveScroll: true, onSuccess: onClose });
    };

    return (
        <Dialog open onOpenChange={(open) => !open && onClose()}>
            <DialogContent>
                <DialogHeader>
                    <DialogTitle>Adjust stock</DialogTitle>
                    <DialogDescription>
                        Correct what a location holds: a count, damage, loss or stock found. It moves at the current
                        average cost.
                    </DialogDescription>
                </DialogHeader>
                <form onSubmit={submit} className="grid gap-4">
                    <ProductField
                        companyCode={company.code}
                        value={form.data.product_id}
                        selected={preset.product}
                        onChange={(id) => form.setData('product_id', id)}
                        error={form.errors.product_id}
                    />
                    <LocationField
                        id="adjust-location"
                        label="Location"
                        locations={locations}
                        value={form.data.location_id}
                        onChange={(id) => form.setData('location_id', id)}
                        error={form.errors.location_id}
                    />
                    <div className="grid grid-cols-2 gap-4">
                        <Field data-invalid={!!form.errors.direction}>
                            <FieldLabel id="adjust-direction">Change</FieldLabel>
                            <div role="group" aria-labelledby="adjust-direction" className="flex gap-2">
                                {(['add', 'remove'] as const).map((direction) => (
                                    <Button
                                        key={direction}
                                        type="button"
                                        variant={form.data.direction === direction ? 'default' : 'outline'}
                                        aria-pressed={form.data.direction === direction}
                                        className="flex-1"
                                        onClick={() => form.setData('direction', direction)}
                                    >
                                        {direction === 'add' ? <PlusIcon /> : <MinusIcon />}
                                        {direction === 'add' ? 'Add' : 'Remove'}
                                    </Button>
                                ))}
                            </div>
                            <FieldError>{form.errors.direction}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.quantity}>
                            <FieldLabel htmlFor="adjust-quantity">Quantity</FieldLabel>
                            <QuantityInput
                                id="adjust-quantity"
                                unit={stockUnitOf(product, preset, form.data.product_id)}
                                value={form.data.quantity}
                                onChange={(value) => form.setData('quantity', value)}
                                maxLength={QUANTITY_MAX_LENGTH}
                                aria-invalid={!!form.errors.quantity}
                                required
                            />
                            <FieldError>{form.errors.quantity}</FieldError>
                        </Field>
                    </div>
                    <Field data-invalid={!!form.errors.reason}>
                        <FieldLabel htmlFor="adjust-reason">Reason</FieldLabel>
                        <NativeSelect
                            id="adjust-reason"
                            value={form.data.reason}
                            onChange={(event) => form.setData('reason', event.target.value as AdjustmentReason | '')}
                            aria-invalid={!!form.errors.reason}
                            required
                        >
                            <NativeSelectOption value="">Choose a reason…</NativeSelectOption>
                            {reasons.map((reason) => (
                                <NativeSelectOption key={reason.value} value={reason.value}>
                                    {reason.label}
                                </NativeSelectOption>
                            ))}
                        </NativeSelect>
                        <FieldError>{form.errors.reason}</FieldError>
                    </Field>
                    <NoteField
                        id="adjust-note"
                        value={form.data.note}
                        onChange={(value) => form.setData('note', value)}
                        error={form.errors.note}
                        required={form.data.reason === 'other'}
                    />
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {form.data.direction === 'add' ? 'Add stock' : 'Remove stock'}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
