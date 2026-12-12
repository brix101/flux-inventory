import { DecimalInput } from '@/components/fields/decimal-input';
import { RECORD_CARD, RECORD_CARD_HEADER } from '@/components/record/record-page';
import { UnsavedBadge } from '@/components/record/save-actions';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { checkTolerance } from '@/lib/receipt-tolerance';
import { fieldHint } from '@/lib/sku-format';

interface Props {
    /** As typed. */
    value: string;
    /** As loaded or last saved. */
    baseline: string;
    error?: string;
    editable: boolean;
    onChange: (value: string) => void;
}

/**
 * Settings → Company's Receiving card: the over-receipt tolerance, saved by the page's Save with
 * the other cards.
 */
export function ReceivingCard({ value, baseline, error, editable, onChange }: Props) {
    const changed = value !== baseline;
    const hint = fieldHint(error, changed, () => checkTolerance(value));

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
                <CardTitle className="flex flex-wrap items-center gap-2">
                    Receiving
                    <UnsavedBadge show={changed} />
                </CardTitle>
                <CardDescription>Applies to every purchase order line, in any unit.</CardDescription>
            </CardHeader>
            <CardContent className="grid gap-4 md:grid-cols-3">
                <Field data-invalid={!!hint} className="md:col-span-2">
                    <FieldLabel htmlFor="receipt_tolerance">Over-receipt tolerance (%)</FieldLabel>
                    <DecimalInput
                        id="receipt_tolerance"
                        scale={2}
                        after="%"
                        value={value}
                        onChange={onChange}
                        disabled={!editable}
                        aria-invalid={!!hint || undefined}
                        aria-describedby={hint ? 'receipt_tolerance_error' : 'receipt_tolerance_hint'}
                        className="max-w-40"
                        required
                    />
                    <FieldDescription id="receipt_tolerance_hint">
                        How much more than ordered a receipt may bring in. 0 means exactly what was ordered.
                    </FieldDescription>
                    <FieldError id="receipt_tolerance_error">{hint}</FieldError>
                </Field>
            </CardContent>
        </Card>
    );
}
