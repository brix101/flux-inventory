import { useForm } from '@inertiajs/react';

import { MoneyInput } from '@/components/fields/money-input';
import { QuantityInput } from '@/components/fields/quantity-input';
import {
    LocationField,
    NoteField,
    PRICE_MAX_LENGTH,
    ProductField,
    QUANTITY_MAX_LENGTH,
    mainLocationId,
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
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import type { Company } from '@/types';
import type { StockLocation, StockPreset, StockUnit } from '@/types/stock';

interface Props {
    company: Company;
    preset: StockPreset;
    locations: StockLocation[];
    units: StockUnit[];
    /** Whether the unit price is asked (`products:edit`); otherwise stock comes in at the current average cost. */
    setCost: boolean;
    onClose: () => void;
}

interface ReceiptData {
    product_id: number | null;
    to_location_id: number | null;
    quantity: string;
    /** `null`: the product's purchase unit here. */
    unit_id: number | null;
    unit_price: string;
    note: string;
}

/** Receive one product into a location, in any unit of its category. Mount it only while open. */
export function ReceiveDialog({ company, preset, locations, units, setCost, onClose }: Props) {
    const form = useForm<ReceiptData>({
        product_id: preset.product?.value ?? null,
        to_location_id: preset.locationId ?? mainLocationId(locations),
        quantity: '',
        unit_id: null,
        unit_price: '',
        note: '',
    });
    const product = useStockProduct(company.code, form.data.product_id);
    const choices = product ? units.filter((unit) => unit.unitCategoryId === product.unitCategoryId) : [];
    const unitId = form.data.unit_id ?? product?.purchaseUnitId ?? null;
    const unitName = choices.find((unit) => unit.id === unitId)?.name;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({
            ...data,
            unit_id: unitId,
            // Never sent without `products:edit`: the server doesn't read it then.
            unit_price: setCost ? data.unit_price : undefined,
        }));
        form.post(`/${company.code}/stock/receipts`, { preserveScroll: true, onSuccess: onClose });
    };

    return (
        <Dialog open onOpenChange={(open) => !open && onClose()}>
            <DialogContent>
                <DialogHeader>
                    <DialogTitle>Receive stock</DialogTitle>
                    <DialogDescription>
                        Stock that came in from outside, such as a delivery.
                        {setCost ? '' : ' It comes in at the current average cost.'}
                    </DialogDescription>
                </DialogHeader>
                <form onSubmit={submit} className="grid gap-4">
                    <ProductField
                        companyCode={company.code}
                        value={form.data.product_id}
                        selected={preset.product}
                        onChange={(id) => form.setData((data) => ({ ...data, product_id: id, unit_id: null }))}
                        error={form.errors.product_id}
                    />
                    <LocationField
                        id="receive-location"
                        label="Into"
                        locations={locations}
                        value={form.data.to_location_id}
                        onChange={(id) => form.setData('to_location_id', id)}
                        error={form.errors.to_location_id}
                    />
                    <div className="grid grid-cols-2 gap-4">
                        <Field data-invalid={!!form.errors.quantity}>
                            <FieldLabel htmlFor="receive-quantity">Quantity</FieldLabel>
                            <QuantityInput
                                id="receive-quantity"
                                value={form.data.quantity}
                                onChange={(value) => form.setData('quantity', value)}
                                maxLength={QUANTITY_MAX_LENGTH}
                                aria-invalid={!!form.errors.quantity}
                                required
                            />
                            <FieldError>{form.errors.quantity}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.unit_id}>
                            <FieldLabel htmlFor="receive-unit">Unit</FieldLabel>
                            <NativeSelect
                                id="receive-unit"
                                value={unitId === null ? '' : String(unitId)}
                                onChange={(event) => form.setData('unit_id', Number(event.target.value))}
                                disabled={!product}
                                aria-invalid={!!form.errors.unit_id}
                            >
                                {!product && <NativeSelectOption value="">Pick a product</NativeSelectOption>}
                                {choices.map((unit) => (
                                    <NativeSelectOption key={unit.id} value={unit.id}>
                                        {unit.name}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            <FieldError>{form.errors.unit_id}</FieldError>
                        </Field>
                    </div>
                    {product && unitId !== product.stockUnitId && (
                        <FieldDescription>
                            Stock is kept in {product.stockUnit}; the server converts it.
                        </FieldDescription>
                    )}
                    {setCost && (
                        <Field data-invalid={!!form.errors.unit_price}>
                            <FieldLabel htmlFor="receive-price">
                                Unit price{unitName ? ` per ${unitName}` : ''}
                            </FieldLabel>
                            <MoneyInput
                                id="receive-price"
                                scale={4}
                                value={form.data.unit_price}
                                onChange={(value) => form.setData('unit_price', value)}
                                maxLength={PRICE_MAX_LENGTH}
                                aria-invalid={!!form.errors.unit_price}
                                required
                            />
                            <FieldDescription>
                                What one {unitName ?? 'unit'} cost: it sets the average cost, and nothing revalues it
                                later.
                            </FieldDescription>
                            <FieldError>{form.errors.unit_price}</FieldError>
                        </Field>
                    )}
                    <NoteField
                        id="receive-note"
                        value={form.data.note}
                        onChange={(value) => form.setData('note', value)}
                        error={form.errors.note}
                        required
                        description="Say where this stock came from; receipts from purchase orders come later."
                    />
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            Receive
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
