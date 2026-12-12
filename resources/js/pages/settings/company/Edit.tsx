import { useForm, type InertiaFormProps } from '@inertiajs/react';
import { useRef } from 'react';

import { useConfirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { DocumentNumbersCard } from '@/components/settings/document-numbers-card';
import { ReceivingCard } from '@/components/settings/receiving-card';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { useCan } from '@/hooks/use-can';
import { useRecordSave } from '@/hooks/use-record-save';
import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { AppLayout } from '@/layouts/app-layout';
import {
    changedDocumentRows,
    documentRows,
    keepRowEdits,
    type DocumentRowData,
    type DocumentRows,
} from '@/lib/document-numbers';
import { keepEdits, submitPart, type SaveResult } from '@/lib/record-save';
import {
    asNumber,
    checkDigits,
    checkNextNumber,
    checkPrefixPattern,
    fieldHint,
    fillPrefix,
    NEXT_NUMBER_MAX,
    numberPreview,
    PADDING_DIGITS,
    PREFIX_PATTERN_MAX_CHARS,
    sameSeries,
    wholeNumber,
} from '@/lib/sku-format';
import type { Company, HistoryEntry } from '@/types';
import type { DocumentNumbering, ProductNumbering, Receiving } from '@/types/settings';

interface Props {
    company: Company;
    /** The company's local date (`2026-06-01`), which the previews fill in. */
    today: string;
    products: ProductNumbering;
    documentNumbers: DocumentNumbering[];
    receiving: Receiving;
    history?: HistoryEntry[];
}

/** What the form holds: inputs as typed, numbers included. */
interface SettingsData {
    sku_prefix: string;
    sku_padding: string;
    next_sku_number: string;
    document_numbers: DocumentRows;
    receipt_tolerance: string;
}

function settingsData({ products, documentNumbers, receiving }: Props): SettingsData {
    return {
        sku_prefix: products.skuPrefix,
        sku_padding: String(products.skuPadding),
        next_sku_number: String(products.nextSkuNumber),
        document_numbers: documentRows(documentNumbers),
        receipt_tolerance: receiving.receiptTolerance,
    };
}

/**
 * What Save sends: the Products card's fields, its next number only when changed (the server keeps
 * it otherwise), only the changed document number rows with only their changed fields, and the
 * tolerance only when changed (blank goes as `null`, refused like a blank next number).
 */
function request(data: SettingsData, baseline: SettingsData) {
    const documentNumbers = changedDocumentRows(data.document_numbers, baseline.document_numbers);

    return {
        sku_prefix: data.sku_prefix,
        sku_padding: asNumber(data.sku_padding),
        ...(data.next_sku_number !== baseline.next_sku_number && {
            next_sku_number: data.next_sku_number.trim() === '' ? null : asNumber(data.next_sku_number),
        }),
        ...(documentNumbers && { document_numbers: documentNumbers }),
        ...(data.receipt_tolerance !== baseline.receipt_tolerance && {
            receipt_tolerance: data.receipt_tolerance.trim() === '' ? null : data.receipt_tolerance.trim(),
        }),
    };
}

/** The Products card differs from what was loaded or last saved. */
function productsChanged(data: SettingsData, baseline: SettingsData): boolean {
    return (
        data.sku_prefix !== baseline.sku_prefix ||
        data.sku_padding !== baseline.sku_padding ||
        data.next_sku_number !== baseline.next_sku_number
    );
}

export default function CompanySettings(props: Props) {
    return (
        <AppLayout title="Company">
            <CompanySettingsRecord key={props.company.id} {...props} />
        </AppLayout>
    );
}

function CompanySettingsRecord(props: Props) {
    const { company, history, products, documentNumbers, today } = props;
    const can = useCan();
    const confirm = useConfirm();
    const editable = can('settings:edit');
    const form = useForm<SettingsData>(settingsData(props));
    // What the form was built from or last given by the server: the next number is sent only
    // when it differs, and the preview compares the pattern with the saved one.
    const baseline = useRef(settingsData(props));

    const saveSettings = async (): Promise<SaveResult> => {
        // The next number of a shared prefix moves the other companies' next SKU too (not when the
        // pattern moves to another series in the same save).
        const movesShared =
            form.data.next_sku_number !== baseline.current.next_sku_number &&
            products.sharedWith.length > 0 &&
            sameSeries(form.data.sku_prefix.trim(), products.skuPrefix, props.today);
        if (movesShared) {
            const confirmed = await confirm({
                title: 'Move the shared series?',
                description: `This also moves the next SKU for ${products.sharedWith.join(', ')}.`,
                confirmLabel: 'Save',
            });
            if (!confirmed) return 'cancelled';
        }
        let sent = form.data;
        form.transform((data) => {
            sent = data;
            return request(data, baseline.current);
        });
        return submitPart(
            (options) => form.put(`/${company.code}/settings/company`, options),
            {
                preserveScroll: true,
                // The next numbers are the new prefixes' now: take the server's values for every field
                // (each document row's too) not touched while it saved.
                onSuccess: (page) => {
                    if (
                        !('products' in page.props) ||
                        !('documentNumbers' in page.props) ||
                        !('receiving' in page.props)
                    )
                        return;
                    const saved = settingsData(page.props as unknown as Props);
                    form.setData((current) => ({
                        ...keepEdits(current, sent, saved),
                        document_numbers: keepRowEdits(
                            current.document_numbers,
                            sent.document_numbers,
                            saved.document_numbers,
                        ),
                    }));
                    form.setDefaults(saved);
                    baseline.current = saved;
                },
            },
            form,
        );
    };

    const record = useRecordSave([{ form, editable, save: saveSettings }]);
    const save = () => void record.save();
    useSaveShortcut(save, record.dirty && !record.running);

    const setDocumentField = (code: string, field: keyof DocumentRowData, value: string) =>
        form.setData((data) => ({
            ...data,
            document_numbers: {
                ...data.document_numbers,
                [code]: { ...data.document_numbers[code], [field]: value },
            },
        }));

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    return (
        <RecordPage
            header={
                <RecordHeader
                    title="Company"
                    description={company.name}
                    actions={
                        editable && (
                            <SaveActions
                                isNew={false}
                                dirty={record.dirty}
                                running={record.running}
                                onSave={save}
                                onDiscard={record.discard}
                            />
                        )
                    }
                />
            }
            aside={<HistoryPanel history={history} timeZone={company.timezone} />}
        >
            <CompanyCard company={company} />
            <form onSubmit={submit} className="contents">
                <fieldset disabled={!editable || record.running} className="contents">
                    <ProductsCard {...props} form={form} baseline={baseline.current} editable={editable} />
                    <DocumentNumbersCard
                        numberings={documentNumbers}
                        today={today}
                        rows={form.data.document_numbers}
                        baseline={baseline.current.document_numbers}
                        errors={form.errors as Record<string, string | undefined>}
                        editable={editable}
                        dirty={
                            changedDocumentRows(form.data.document_numbers, baseline.current.document_numbers) !== null
                        }
                        onChange={setDocumentField}
                    />
                    <ReceivingCard
                        value={form.data.receipt_tolerance}
                        baseline={baseline.current.receipt_tolerance}
                        error={form.errors.receipt_tolerance}
                        editable={editable}
                        onChange={(value) => form.setData('receipt_tolerance', value)}
                    />
                    <EnterSubmits />
                </fieldset>
            </form>
        </RecordPage>
    );
}

function CompanyCard({ company }: { company: Company }) {
    const rows = [
        ['Name', company.name],
        ['Code', company.code],
        ['Currency', company.currency],
        ['Timezone', company.timezone],
    ];

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
                <CardTitle>Company details</CardTitle>
                <CardDescription>Set when the company was created.</CardDescription>
            </CardHeader>
            <CardContent>
                <dl className="grid gap-4 text-sm sm:grid-cols-2">
                    {rows.map(([label, value]) => (
                        <div key={label} className="grid gap-0.5">
                            <dt className="text-muted-foreground">{label}</dt>
                            <dd className="font-medium">{value}</dd>
                        </div>
                    ))}
                </dl>
            </CardContent>
        </Card>
    );
}

/** The prefix placeholders, each shown with what it fills in today. */
const PLACEHOLDERS = [
    { code: '{year}', note: 'Year' },
    { code: '{yy}', note: 'Year, two digits' },
    { code: '{month}', note: 'Month, only with {year} or {yy}; restarts the count each month' },
];

interface ProductsCardProps extends Props {
    form: InertiaFormProps<SettingsData>;
    baseline: SettingsData;
    editable: boolean;
}

function ProductsCard({ products, today, form, baseline, editable }: ProductsCardProps) {
    const { data, errors } = form;
    // The server trims what's typed before checking it.
    const pattern = data.sku_prefix.trim();
    const digits = wholeNumber(data.sku_padding);
    const nextNumber = wholeNumber(data.next_sku_number);
    const hint = (field: 'sku_prefix' | 'sku_padding' | 'next_sku_number', check: () => string | null) =>
        fieldHint(errors[field], data[field] !== baseline[field], check);
    const prefixError = hint('sku_prefix', () => checkPrefixPattern(pattern));
    const digitsError = hint('sku_padding', () => checkDigits(digits));
    const nextError = hint('next_sku_number', () => checkNextNumber(nextNumber));

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
                <CardTitle className="flex flex-wrap items-center gap-2">
                    Products
                    <UnsavedBadge show={productsChanged(data, baseline)} />
                </CardTitle>
                <CardDescription>Every new product gets the next SKU when it's created.</CardDescription>
            </CardHeader>
            <CardContent className="grid gap-4 md:grid-cols-3">
                <Field data-invalid={!!prefixError} className="md:col-span-3">
                    <FieldLabel htmlFor="sku_prefix">SKU prefix</FieldLabel>
                    <Input
                        id="sku_prefix"
                        value={data.sku_prefix}
                        onChange={(event) => form.setData('sku_prefix', event.target.value)}
                        aria-invalid={!!prefixError || undefined}
                        aria-describedby={prefixError ? 'sku_prefix_error' : undefined}
                        maxLength={PREFIX_PATTERN_MAX_CHARS}
                        placeholder={products.defaultSkuPrefix}
                        autoComplete="off"
                        spellCheck={false}
                        className="font-mono"
                        required
                    />
                    <FieldDescription>
                        Capital letters, digits and <code>- / . _</code>, plus placeholders filled in with this
                        company&apos;s date:
                    </FieldDescription>
                    <dl className="grid grid-cols-[auto_auto_1fr] gap-x-3 gap-y-1 text-sm text-muted-foreground">
                        {PLACEHOLDERS.map(({ code, note }) => (
                            <div key={code} className="contents">
                                <dt>
                                    <code className="text-foreground">{code}</code>
                                </dt>
                                <dd className="font-mono tabular-nums">{fillPrefix(code, today)}</dd>
                                <dd>{note}</dd>
                            </div>
                        ))}
                    </dl>
                    <FieldDescription>
                        The count restarts whenever the filled-in prefix changes, so <code>{'{yy}'}</code> restarts it
                        each year.
                    </FieldDescription>
                    <FieldError id="sku_prefix_error">{prefixError}</FieldError>
                </Field>
                <Field data-invalid={!!digitsError}>
                    <FieldLabel htmlFor="sku_padding">Digits</FieldLabel>
                    <Input
                        id="sku_padding"
                        type="number"
                        inputMode="numeric"
                        min={PADDING_DIGITS.min}
                        max={PADDING_DIGITS.max}
                        step={1}
                        value={data.sku_padding}
                        onChange={(event) => form.setData('sku_padding', event.target.value)}
                        aria-invalid={!!digitsError || undefined}
                        aria-describedby={digitsError ? 'sku_padding_error' : undefined}
                        required
                    />
                    <FieldDescription>
                        {PADDING_DIGITS.min} to {PADDING_DIGITS.max}; a number outgrowing them gets more.
                    </FieldDescription>
                    <FieldError id="sku_padding_error">{digitsError}</FieldError>
                </Field>
                <Field data-invalid={!!nextError}>
                    <FieldLabel htmlFor="next_sku_number">Next number</FieldLabel>
                    <Input
                        id="next_sku_number"
                        type="number"
                        inputMode="numeric"
                        min={1}
                        max={NEXT_NUMBER_MAX}
                        step={1}
                        value={data.next_sku_number}
                        onChange={(event) => form.setData('next_sku_number', event.target.value)}
                        aria-invalid={!!nextError || undefined}
                        aria-describedby={nextError ? 'next_sku_number_error' : undefined}
                        required
                    />
                    <FieldDescription>
                        Above the highest existing SKU of this prefix
                        {checkPrefixPattern(pattern) === null && ` (${fillPrefix(pattern, today)})`}.
                    </FieldDescription>
                    <FieldError id="next_sku_number_error">{nextError}</FieldError>
                </Field>
                <Field>
                    <FieldLabel htmlFor="sku_preview">Preview</FieldLabel>
                    <output id="sku_preview" className="flex h-8 items-center font-mono font-medium tabular-nums">
                        {editable
                            ? numberPreview({
                                  pattern,
                                  savedPattern: products.skuPrefix,
                                  today,
                                  digits,
                                  nextNumber,
                                  numberChanged: data.next_sku_number !== baseline.next_sku_number,
                                  savedNextNumber: products.nextSkuNumber,
                              })
                            : `Next: ${products.nextSku}`}
                    </output>
                </Field>
                <SharingNote products={products} today={today} />
            </CardContent>
        </Card>
    );
}

/** Who else counts in the saved prefix's series. */
function SharingNote({ products, today }: { products: ProductNumbering; today: string }) {
    const prefix = fillPrefix(products.skuPrefix, today);
    const others = products.sharedWith.join(', ');
    let note: string | null = null;
    if (products.skuPrefix === products.defaultSkuPrefix) {
        note =
            `${products.defaultSkuPrefix} is the default: every company using it shares the ${prefix} series, ` +
            'so their new products count together.' +
            (others ? ` ${others} ${products.sharedWith.length === 1 ? 'uses' : 'use'} it now.` : '');
    } else if (others) {
        note = `${others} also ${products.sharedWith.length === 1 ? 'uses' : 'use'} ${prefix} today, so you share its counter: new products here and there count together.`;
    }
    if (!note) return null;

    return <p className="text-sm text-muted-foreground md:col-span-3">{note}</p>;
}
