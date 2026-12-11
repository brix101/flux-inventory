import { RECORD_CARD, RECORD_CARD_HEADER } from '@/components/record/record-page';
import { UnsavedBadge } from '@/components/record/save-actions';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import {
    nextNumberGoesBack,
    prefixClash,
    rowPreview,
    type DocumentRowData,
    type DocumentRows,
} from '@/lib/document-numbers';
import {
    checkDigits,
    checkNextNumber,
    checkPrefixPattern,
    fieldHint,
    NEXT_NUMBER_MAX,
    PADDING_DIGITS,
    PREFIX_PATTERN_MAX_CHARS,
    wholeNumber,
} from '@/lib/sku-format';
import { cn } from '@/lib/utils';
import type { DocumentNumbering } from '@/types/settings';

interface Props {
    /** The server's rows: labels, saved formats and next numbers, in registry order. */
    numberings: DocumentNumbering[];
    /** The company's local date, which the previews fill in. */
    today: string;
    /** The rows as typed. */
    rows: DocumentRows;
    /** The rows as loaded or last saved. */
    baseline: DocumentRows;
    /** The save's errors, `document_numbers.PO.prefix` and the card's own `document_numbers`. */
    errors: Record<string, string | undefined>;
    editable: boolean;
    dirty: boolean;
    onChange: (code: string, field: keyof DocumentRowData, value: string) => void;
}

/**
 * Type | Prefix | Digits | Next number | Preview once the card is wide enough. Narrower, the type and
 * its preview share the first line and the three fields the second; on a phone-sized card the
 * prefix gets a line of its own, above Digits and Next number.
 */
const ROW_GRID =
    'grid grid-cols-2 gap-x-3 gap-y-2 @md:grid-cols-[minmax(0,1fr)_4.5rem_6.5rem] @xl:grid-cols-[minmax(0,9rem)_minmax(0,1fr)_5rem_7rem_minmax(0,1fr)] @xl:items-start';

/**
 * Settings → Company's Document numbers card: one row per document type with its prefix pattern,
 * digits and next number, saved by the page's Save with the Products card.
 */
export function DocumentNumbersCard(props: Props) {
    const { numberings, errors, dirty } = props;
    const cardError = errors['document_numbers'];

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
                <CardTitle className="flex flex-wrap items-center gap-2">
                    Document numbers
                    <UnsavedBadge show={dirty} />
                </CardTitle>
                <CardDescription>
                    Each type counts on its own, with the same prefix rules and placeholders as SKUs.
                </CardDescription>
            </CardHeader>
            <CardContent className="@container">
                <div aria-hidden className={cn(ROW_GRID, 'hidden pb-2 text-sm text-muted-foreground @xl:grid')}>
                    <span>Type</span>
                    <span>Prefix</span>
                    <span>Digits</span>
                    <span>Next number</span>
                    <span>Preview</span>
                </div>
                <div className="divide-y border-t">
                    {numberings.map((numbering) => (
                        <DocumentRow key={numbering.code} {...props} numbering={numbering} />
                    ))}
                </div>
                {cardError && <FieldError className="pt-3">{cardError}</FieldError>}
            </CardContent>
        </Card>
    );
}

function DocumentRow({
    numbering,
    numberings,
    today,
    rows,
    baseline,
    errors,
    editable,
    onChange,
}: Props & { numbering: DocumentNumbering }) {
    const { code, label } = numbering;
    const row = rows[code];
    const saved = baseline[code];
    if (!row || !saved) return null;

    // The server trims what's typed before checking it.
    const pattern = row.prefix.trim();
    const digits = wholeNumber(row.padding);
    const nextNumber = wholeNumber(row.next_number);
    const hint = (field: keyof DocumentRowData, check: () => string | null) =>
        fieldHint(errors[`document_numbers.${code}.${field}`], row[field] !== saved[field], check);
    const prefixError = hint(
        'prefix',
        () => checkPrefixPattern(pattern) ?? prefixClash(code, rows, baseline, numberings, today),
    );
    const digitsError = hint('padding', () => checkDigits(digits));
    const nextError = hint(
        'next_number',
        () => checkNextNumber(nextNumber) ?? nextNumberGoesBack(row, numbering, today),
    );
    const preview = editable ? rowPreview(code, rows, baseline, numberings, today) : `Next: ${numbering.next}`;
    const id = (field: string) => `document_numbers_${code}_${field}`;
    const errorId = (field: keyof DocumentRowData) => `${id(field)}_error`;
    // Field labels show only while rows are stacked; the header row names the columns otherwise.
    const columnLabel = '@xl:sr-only';

    return (
        <div role="group" aria-labelledby={id('label')} className={cn(ROW_GRID, 'py-3')}>
            <div
                id={id('label')}
                className="col-start-1 row-start-1 self-center text-sm font-medium @xl:col-start-auto @xl:row-start-auto @xl:flex @xl:h-8 @xl:items-center @xl:self-start"
            >
                {label}
            </div>
            <Field data-invalid={!!prefixError} className="col-span-2 gap-1.5 @md:col-span-1">
                <FieldLabel htmlFor={id('prefix')} className={columnLabel}>
                    Prefix
                </FieldLabel>
                <Input
                    id={id('prefix')}
                    value={row.prefix}
                    onChange={(event) => onChange(code, 'prefix', event.target.value)}
                    aria-invalid={!!prefixError || undefined}
                    aria-describedby={prefixError ? errorId('prefix') : undefined}
                    maxLength={PREFIX_PATTERN_MAX_CHARS}
                    autoComplete="off"
                    spellCheck={false}
                    className="font-mono"
                    required
                />
                <FieldError id={errorId('prefix')}>{prefixError}</FieldError>
            </Field>
            <Field data-invalid={!!digitsError} className="gap-1.5">
                <FieldLabel htmlFor={id('padding')} className={columnLabel}>
                    Digits
                </FieldLabel>
                <Input
                    id={id('padding')}
                    type="number"
                    inputMode="numeric"
                    min={PADDING_DIGITS.min}
                    max={PADDING_DIGITS.max}
                    step={1}
                    value={row.padding}
                    onChange={(event) => onChange(code, 'padding', event.target.value)}
                    aria-invalid={!!digitsError || undefined}
                    aria-describedby={digitsError ? errorId('padding') : undefined}
                    className="tabular-nums"
                    required
                />
                <FieldError id={errorId('padding')}>{digitsError}</FieldError>
            </Field>
            <Field data-invalid={!!nextError} className="gap-1.5">
                <FieldLabel htmlFor={id('next_number')} className={columnLabel}>
                    Next number
                </FieldLabel>
                <Input
                    id={id('next_number')}
                    type="number"
                    inputMode="numeric"
                    min={1}
                    max={NEXT_NUMBER_MAX}
                    step={1}
                    value={row.next_number}
                    onChange={(event) => onChange(code, 'next_number', event.target.value)}
                    aria-invalid={!!nextError || undefined}
                    aria-describedby={nextError ? errorId('next_number') : undefined}
                    className="tabular-nums"
                    required
                />
                <FieldError id={errorId('next_number')}>{nextError}</FieldError>
            </Field>
            <Field className="col-start-2 row-start-1 gap-1.5 self-center @md:col-span-2 @xl:col-span-1 @xl:col-start-auto @xl:row-start-auto @xl:self-start">
                <FieldLabel htmlFor={id('preview')} className="sr-only">
                    Preview
                </FieldLabel>
                <output
                    id={id('preview')}
                    className="flex min-h-8 items-center justify-end text-right font-mono text-sm break-all tabular-nums @xl:justify-start @xl:text-left"
                >
                    {preview}
                </output>
            </Field>
        </div>
    );
}
