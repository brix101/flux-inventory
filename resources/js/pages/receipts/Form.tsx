import { useForm } from '@inertiajs/react';
import { toast } from 'sonner';

import { RecordHeader } from '@/components/record/record-header';
import { RECORD_CARD, RecordPage } from '@/components/record/record-page';
import { UnsavedBadge } from '@/components/record/save-actions';
import { ReceiptLines } from '@/components/receiving/receipt-lines';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import { approvalError } from '@/lib/approvals';
import { emptyQuantities, isAllFilled, receiptPayload, receiveAll, type ReceiveQuantities } from '@/lib/receipt-lines';
import { submitPart } from '@/lib/record-save';
import type { Company } from '@/types';
import type { ReceiptFormData, ReceiveLocation, ReceiveOrder } from '@/types/receiving';

interface Props {
    company: Company;
    order: ReceiveOrder;
    /** This company's active locations. */
    locations: ReceiveLocation[];
    /** The main location, where the page starts (`null` with no active location). */
    defaultLocationId: number | null;
}

interface ReceiveData {
    location_id: number | null;
    supplier_reference: string;
    notes: string;
    quantities: ReceiveQuantities;
}

/** The longest supplier's reference (`Receipt::MAX_REFERENCE`) and notes the server keeps. */
const REFERENCE_LIMIT = 64;
const NOTES_LIMIT = 5000;

/** Errors shown above the card: the PO's state changed, someone received meanwhile, or a number was just taken. */
const TOP_ERRORS = ['state', 'number'] as const;

/** Errors the page shows next to a field, a row or above the card; any other gets a toast. */
function isPlaced(field: string): boolean {
    return (
        field === 'lines' ||
        /^lines\.\d+\.quantity$/.test(field) ||
        ['location_id', 'supplier_reference', 'notes', ...TOP_ERRORS].includes(field)
    );
}

/** Receive goods against an approved or partially received PO: where they went, and how much of each line came. */
export default function ReceiveForm({ company, order, locations, defaultLocationId }: Props) {
    const orderHref = `/${company.code}/purchase-orders/${order.id}`;
    const title = `Receive ${order.number}`;
    const form = useForm<ReceiveData>({
        location_id: defaultLocationId,
        supplier_reference: '',
        notes: '',
        quantities: emptyQuantities(order.lines),
    });
    const errors = form.errors as Partial<Record<string, string>>;
    // Receiving opens the new receipt: that redirect is the post's own, so the guard lets it through.
    useUnsavedChanges(form.isDirty);

    // Receipts are final, so only a click on Receive posts: Enter in a field does nothing.
    const receive = () => {
        if (form.processing) return;
        form.transform((data): ReceiptFormData => ({
            location_id: data.location_id,
            supplier_reference: data.supplier_reference.trim(),
            notes: data.notes.trim(),
            lines: receiptPayload(order.lines, data.quantities),
        }));
        void submitPart(
            (options) => form.post(`/${company.code}/purchase-orders/${order.id}/receipts`, options),
            {
                preserveScroll: true,
                onSuccess: () => form.setDefaults(),
                onError: (all) => {
                    const unplaced = Object.entries(all).find(([field]) => !isPlaced(field));
                    if (unplaced) toast.error(unplaced[1]);
                },
                onHttpException: (response) => {
                    toast.error(approvalError(response.status));
                    return false;
                },
                onNetworkError: () => {
                    toast.error(approvalError(0));
                    return false;
                },
            },
            form,
        );
    };

    const setQuantity = (id: number, quantity: string) =>
        form.setData((data) => ({ ...data, quantities: { ...data.quantities, [id]: quantity } }));

    const topErrors = TOP_ERRORS.map((field) => errors[field]).filter(Boolean);
    const allFilled = isAllFilled(order.lines, form.data.quantities);

    return (
        <AppLayout title={title} breadcrumbs={[{ label: order.number, href: orderHref }, { label: 'Receive' }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={order.supplier}
                        actions={
                            <>
                                <UnsavedBadge show={form.isDirty} />
                                <Button
                                    type="button"
                                    onClick={receive}
                                    disabled={form.processing}
                                    aria-busy={form.processing}
                                >
                                    {form.processing && <Spinner aria-hidden="true" data-icon="inline-start" />}
                                    Receive
                                </Button>
                            </>
                        }
                    />
                }
            >
                {topErrors.length > 0 && (
                    <Alert variant="destructive">
                        <AlertDescription>
                            {topErrors.map((message) => (
                                <p key={message}>{message}</p>
                            ))}
                        </AlertDescription>
                    </Alert>
                )}
                <Card className={RECORD_CARD}>
                    <form onSubmit={(event) => event.preventDefault()} className="flex flex-col gap-4">
                        <fieldset disabled={form.processing} className="contents">
                            <CardContent className="flex flex-col gap-4">
                                <div className="grid max-w-3xl gap-4 sm:grid-cols-2">
                                    <Field data-invalid={!!errors.location_id}>
                                        <FieldLabel htmlFor="location_id">Location</FieldLabel>
                                        <NativeSelect
                                            id="location_id"
                                            value={form.data.location_id ?? ''}
                                            onChange={(event) =>
                                                form.setData(
                                                    'location_id',
                                                    event.target.value === '' ? null : Number(event.target.value),
                                                )
                                            }
                                            aria-invalid={!!errors.location_id || undefined}
                                        >
                                            <NativeSelectOption value="">Choose a location…</NativeSelectOption>
                                            {locations.map((location) => (
                                                <NativeSelectOption key={location.id} value={location.id}>
                                                    {location.name}
                                                </NativeSelectOption>
                                            ))}
                                        </NativeSelect>
                                        <FieldError>{errors.location_id}</FieldError>
                                    </Field>
                                    <Field data-invalid={!!errors.supplier_reference}>
                                        <FieldLabel htmlFor="supplier_reference">Supplier’s reference</FieldLabel>
                                        <Input
                                            id="supplier_reference"
                                            value={form.data.supplier_reference}
                                            onChange={(event) => form.setData('supplier_reference', event.target.value)}
                                            maxLength={REFERENCE_LIMIT}
                                            autoComplete="off"
                                            placeholder="Optional"
                                            aria-invalid={!!errors.supplier_reference || undefined}
                                        />
                                        <FieldDescription>Such as their delivery receipt number</FieldDescription>
                                        <FieldError>{errors.supplier_reference}</FieldError>
                                    </Field>
                                </div>
                                <Field data-invalid={!!errors.notes} className="max-w-3xl">
                                    <FieldLabel htmlFor="notes">Notes</FieldLabel>
                                    <Textarea
                                        id="notes"
                                        value={form.data.notes}
                                        onChange={(event) => form.setData('notes', event.target.value)}
                                        maxLength={NOTES_LIMIT}
                                        rows={2}
                                        className="min-h-14"
                                        aria-invalid={!!errors.notes || undefined}
                                    />
                                    <FieldError>{errors.notes}</FieldError>
                                </Field>
                                <div className="flex flex-wrap items-center justify-between gap-3">
                                    <span className="text-sm text-muted-foreground">
                                        Leave a line empty to receive none of it
                                    </span>
                                    <Button
                                        type="button"
                                        variant="outline"
                                        size="sm"
                                        disabled={form.processing || allFilled}
                                        onClick={() => form.setData('quantities', receiveAll(order.lines))}
                                    >
                                        Receive all
                                    </Button>
                                </div>
                            </CardContent>
                            <ReceiptLines
                                lines={order.lines}
                                quantities={form.data.quantities}
                                onChange={setQuantity}
                                disabled={form.processing}
                                errors={errors}
                            />
                            {errors.lines && (
                                <p className="px-(--card-spacing) text-sm text-destructive" role="alert">
                                    {errors.lines}
                                </p>
                            )}
                        </fieldset>
                    </form>
                </Card>
            </RecordPage>
        </AppLayout>
    );
}
