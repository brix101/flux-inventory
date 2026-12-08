import { useForm } from '@inertiajs/react';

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
import type { Company } from '@/types';
import type { StockLocation, StockPreset } from '@/types/stock';

interface Props {
    company: Company;
    preset: StockPreset;
    locations: StockLocation[];
    onClose: () => void;
}

interface TransferData {
    product_id: number | null;
    from_location_id: number | null;
    to_location_id: number | null;
    quantity: string;
    note: string;
}

/** Move stock of one product from one of the company's locations to another. Mount it only while open. */
export function TransferDialog({ company, preset, locations, onClose }: Props) {
    const form = useForm<TransferData>({
        product_id: preset.product?.value ?? null,
        from_location_id: preset.locationId ?? mainLocationId(locations),
        to_location_id: null,
        quantity: '',
        note: '',
    });
    const product = useStockProduct(company.code, form.data.product_id);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, note: data.note.trim() === '' ? null : data.note }));
        form.post(`/${company.code}/stock/transfers`, { preserveScroll: true, onSuccess: onClose });
    };

    return (
        <Dialog open onOpenChange={(open) => !open && onClose()}>
            <DialogContent>
                <DialogHeader>
                    <DialogTitle>Transfer stock</DialogTitle>
                    <DialogDescription>Move stock between this company's locations.</DialogDescription>
                </DialogHeader>
                <form onSubmit={submit} className="grid gap-4">
                    <ProductField
                        companyCode={company.code}
                        value={form.data.product_id}
                        selected={preset.product}
                        onChange={(id) => form.setData('product_id', id)}
                        error={form.errors.product_id}
                    />
                    <div className="grid grid-cols-2 gap-4">
                        <LocationField
                            id="transfer-from"
                            label="From"
                            locations={locations}
                            value={form.data.from_location_id}
                            onChange={(id) => form.setData('from_location_id', id)}
                            error={form.errors.from_location_id}
                        />
                        <LocationField
                            id="transfer-to"
                            label="To"
                            locations={locations.filter((location) => location.id !== form.data.from_location_id)}
                            value={form.data.to_location_id}
                            onChange={(id) => form.setData('to_location_id', id)}
                            error={form.errors.to_location_id}
                        />
                    </div>
                    <Field data-invalid={!!form.errors.quantity}>
                        <FieldLabel htmlFor="transfer-quantity">Quantity</FieldLabel>
                        <QuantityInput
                            id="transfer-quantity"
                            unit={stockUnitOf(product, preset, form.data.product_id)}
                            value={form.data.quantity}
                            onChange={(value) => form.setData('quantity', value)}
                            maxLength={QUANTITY_MAX_LENGTH}
                            aria-invalid={!!form.errors.quantity}
                            required
                        />
                        <FieldError>{form.errors.quantity}</FieldError>
                    </Field>
                    <NoteField
                        id="transfer-note"
                        value={form.data.note}
                        onChange={(value) => form.setData('note', value)}
                        error={form.errors.note}
                    />
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            Transfer
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
