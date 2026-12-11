import { useForm, usePage } from '@inertiajs/react';

import { useConfirm } from '@/components/confirm-dialog';
import { DecimalInput } from '@/components/fields/decimal-input';
import { MoneyInput } from '@/components/fields/money-input';
import { QuantityInput } from '@/components/fields/quantity-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { PRICE_MAX_LENGTH, QUANTITY_MAX_LENGTH } from '@/components/stock/stock-fields';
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
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { usedByText } from '@/lib/supplier-prices';
import type { Company, SharedProps } from '@/types';
import type { ProductDetail, UnitOption } from '@/types/catalog';
import type { SupplierPriceData, SupplierPriceRow } from '@/types/purchasing';

interface Props {
    company: Company;
    product: ProductDetail;
    /** The units of the product's unit category. */
    units: UnitOption[];
    /** `null`: a new price. */
    row: SupplierPriceRow | null;
    /** Super admins only, on an existing price. */
    changeOwner: boolean;
    onClose: () => void;
}

/** Add or edit one supplier price, saved on its own (not the page's Save). Mount it only while open. */
export function SupplierPriceDialog({ company, product, units, row, changeOwner, onClose }: Props) {
    const confirm = useConfirm();
    const { companies } = usePage<SharedProps>().props;
    const form = useForm<SupplierPriceData>({
        supplier_id: row?.supplier.id ?? null,
        supplier_code: row?.supplierCode ?? '',
        unit_id: row?.unitId ?? product.purchaseUnitId,
        price: row?.price ?? '',
        currency: row?.currency ?? company.currency,
        min_quantity: row?.minQuantity ?? '',
        lead_time_days: row?.leadTimeDays === null || row === null ? '' : String(row.leadTimeDays),
        owner_company_id: row?.ownerCompany.id ?? null,
    });
    const unitName = units.find((unit) => unit.id === form.data.unit_id)?.name;
    const currency = form.data.currency.length === 3 ? form.data.currency : company.currency;
    // The owner may be a company that's no longer active, which the shared list leaves out.
    const owners =
        row && !companies.some((other) => other.id === row.ownerCompany.id)
            ? [row.ownerCompany, ...companies]
            : companies;

    const submit = async (event: React.FormEvent) => {
        event.preventDefault();
        if (row && row.usedBy.length > 0) {
            const confirmed = await confirm({
                title: 'Change it for every company?',
                description: usedByText(row.usedBy),
                confirmLabel: 'Save',
            });
            if (!confirmed) return;
        }
        form.transform(({ owner_company_id, ...data }) => (changeOwner ? { ...data, owner_company_id } : data));
        const base = `/${company.code}/products/${product.id}/supplier-prices`;
        const options = {
            // A sync visit would cancel the page's Save, or be cancelled by it after the server saved.
            async: true,
            preserveScroll: true,
            errorBag: 'supplier_price',
            // The product's forms keep what is being typed in them.
            only: ['supplierPrices', 'history', 'status'],
            onSuccess: onClose,
        };
        if (row) {
            form.put(`${base}/${row.id}`, options);
        } else {
            form.post(base, options);
        }
    };

    return (
        <Dialog open onOpenChange={(open) => !open && onClose()}>
            <DialogContent>
                <DialogHeader>
                    <DialogTitle>{row ? 'Edit supplier price' : 'Add supplier price'}</DialogTitle>
                    <DialogDescription>
                        Shared by every company. A purchase order line fills in its price only in a company that works
                        in its currency.
                    </DialogDescription>
                </DialogHeader>
                <form onSubmit={submit} className="grid gap-4">
                    <Field data-invalid={!!form.errors.supplier_id}>
                        <FieldLabel htmlFor="supplier-price-supplier">Supplier</FieldLabel>
                        <RecordPicker
                            id="supplier-price-supplier"
                            searchUrl={`/${company.code}/contacts/search?role=supplier`}
                            selectedOption={row && { value: row.supplier.id, label: row.supplier.name }}
                            value={form.data.supplier_id}
                            onChange={(id) => form.setData('supplier_id', id)}
                            placeholder="Search suppliers…"
                            emptyText="No active supplier found."
                            invalid={!!form.errors.supplier_id}
                        />
                        <FieldError>{form.errors.supplier_id}</FieldError>
                    </Field>
                    <Field data-invalid={!!form.errors.supplier_code}>
                        <FieldLabel htmlFor="supplier-price-code">Supplier code</FieldLabel>
                        <Input
                            id="supplier-price-code"
                            value={form.data.supplier_code}
                            onChange={(event) => form.setData('supplier_code', event.target.value)}
                            maxLength={64}
                            aria-invalid={!!form.errors.supplier_code}
                        />
                        <FieldDescription>
                            The supplier's own code for this product, copied onto PO lines.
                        </FieldDescription>
                        <FieldError>{form.errors.supplier_code}</FieldError>
                    </Field>
                    <div className="grid grid-cols-[1fr_6rem] items-start gap-4">
                        <Field data-invalid={!!form.errors.price}>
                            <FieldLabel htmlFor="supplier-price-price">
                                Price{unitName ? ` per ${unitName}` : ''}
                            </FieldLabel>
                            <MoneyInput
                                id="supplier-price-price"
                                scale={4}
                                currency={currency}
                                value={form.data.price}
                                onChange={(value) => form.setData('price', value)}
                                maxLength={PRICE_MAX_LENGTH}
                                aria-invalid={!!form.errors.price}
                                required
                            />
                            <FieldError>{form.errors.price}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.currency}>
                            <FieldLabel htmlFor="supplier-price-currency">Currency</FieldLabel>
                            <Input
                                id="supplier-price-currency"
                                value={form.data.currency}
                                onChange={(event) =>
                                    form.setData('currency', event.target.value.toUpperCase().replace(/[^A-Z]/g, ''))
                                }
                                maxLength={3}
                                autoComplete="off"
                                className="uppercase"
                                aria-invalid={!!form.errors.currency}
                                aria-describedby={form.errors.currency ? 'supplier-price-currency-error' : undefined}
                                required
                            />
                            <FieldError id="supplier-price-currency-error">{form.errors.currency}</FieldError>
                        </Field>
                    </div>
                    <Field data-invalid={!!form.errors.unit_id}>
                        <FieldLabel htmlFor="supplier-price-unit">Unit</FieldLabel>
                        <NativeSelect
                            id="supplier-price-unit"
                            value={form.data.unit_id === null ? '' : String(form.data.unit_id)}
                            onChange={(event) => form.setData('unit_id', Number(event.target.value))}
                            aria-invalid={!!form.errors.unit_id}
                        >
                            {units.map((unit) => (
                                <NativeSelectOption key={unit.id} value={unit.id}>
                                    {unit.name}
                                </NativeSelectOption>
                            ))}
                        </NativeSelect>
                        <FieldError>{form.errors.unit_id}</FieldError>
                    </Field>
                    <div className="grid gap-4 sm:grid-cols-2">
                        <Field data-invalid={!!form.errors.min_quantity}>
                            <FieldLabel htmlFor="supplier-price-minimum">Minimum</FieldLabel>
                            <QuantityInput
                                id="supplier-price-minimum"
                                unit={unitName}
                                value={form.data.min_quantity}
                                onChange={(value) => form.setData('min_quantity', value)}
                                maxLength={QUANTITY_MAX_LENGTH}
                                aria-invalid={!!form.errors.min_quantity}
                            />
                            <FieldError>{form.errors.min_quantity}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.lead_time_days}>
                            <FieldLabel htmlFor="supplier-price-lead-time">Lead time</FieldLabel>
                            <DecimalInput
                                id="supplier-price-lead-time"
                                scale={0}
                                after="days"
                                value={form.data.lead_time_days}
                                onChange={(value) => form.setData('lead_time_days', value)}
                                maxLength={3}
                                aria-invalid={!!form.errors.lead_time_days}
                            />
                            <FieldError>{form.errors.lead_time_days}</FieldError>
                        </Field>
                    </div>
                    <FieldDescription>
                        The minimum is a hint: below it the price still fills in. The lead time sets a new PO's expected
                        date.
                    </FieldDescription>
                    {row && changeOwner && (
                        <Field data-invalid={!!form.errors.owner_company_id}>
                            <FieldLabel htmlFor="supplier-price-owner">Owned by</FieldLabel>
                            <NativeSelect
                                id="supplier-price-owner"
                                value={form.data.owner_company_id ?? row.ownerCompany.id}
                                onChange={(event) => form.setData('owner_company_id', Number(event.target.value))}
                                aria-invalid={!!form.errors.owner_company_id}
                            >
                                {owners.map((owner) => (
                                    <NativeSelectOption key={owner.id} value={owner.id}>
                                        {owner.name}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            <FieldError>{form.errors.owner_company_id}</FieldError>
                        </Field>
                    )}
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {row ? 'Save' : 'Add'}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
