import { Link, router, useForm } from '@inertiajs/react';
import { BanIcon, LockIcon, PackageXIcon, Undo2Icon, UserCheckIcon } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { DateField } from '@/components/fields/date-field';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { LinesTable, useTotalsPreview } from '@/components/purchasing/lines-table';
import { ApprovalBar } from '@/components/record/approval-bar';
import { AskToCheckDialog } from '@/components/record/ask-to-check-dialog';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, type RecordMenuItem } from '@/components/record/record-menu';
import { RecordPager, useBackToList } from '@/components/record/record-pager';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { StatusBar, type StatusStep } from '@/components/record/status-bar';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader } from '@/components/ui/card';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useRecordSave } from '@/hooks/use-record-save';
import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { AppLayout } from '@/layouts/app-layout';
import { approvalError } from '@/lib/approvals';
import { formatDate, formatDateTime } from '@/lib/history';
import { formatQuantity } from '@/lib/quantity';
import { draftOf, linesPayload, withSupplierChanged, type LineDraft } from '@/lib/purchase-lines';
import { submitPart, type SaveResult } from '@/lib/record-save';
import { cn } from '@/lib/utils';
import type { Company, HistoryEntry } from '@/types';
import type { Note } from '@/types/notes';
import type {
    ApprovalBarData,
    PoAbilities,
    PoLineDefaults,
    PoPageOrder,
    PoState,
    PoTotalsPreview,
    PoUnit,
} from '@/types/purchasing';

interface Props {
    company: Company;
    order: PoPageOrder | null;
    units: PoUnit[];
    can: PoAbilities;
    /** The approval bar for the viewer (`approvals::bar`); `null` on a new PO. */
    approval: ApprovalBarData | null;
    history?: HistoryEntry[];
    /** This company's notes on the PO (deferred with the history). */
    notes?: Note[];
}

interface OrderData {
    supplier_id: number | null;
    /** `YYYY-MM-DD`, or `''` for none (on create: filled in from the lead times). */
    expected_date: string;
    notes: string;
    lines: LineDraft[];
}

/** The most lines a PO may have (`PurchaseOrder::MAX_LINES`). */
const MAX_LINES = 200;

/** States where the supplier and lines can change. */
const LINES_EDITABLE: PoState[] = ['draft'];
/** States where the expected date and notes can change. */
const HEADER_EDITABLE: PoState[] = ['draft', 'approved', 'partially_received', 'received'];
/** States where the expected date is the one thing left to change: it says so under the field. */
const CHANGEABLE_AFTER_APPROVAL: PoState[] = ['approved', 'partially_received'];
/** Why a step that leaves or reloads the page waits: the edits would be lost or left behind. */
const SAVE_FIRST = 'Save or discard your changes first';
/** States Cancel is offered in (a request waiting for approval is withdrawn with it). */
const CANCELLABLE: PoState[] = ['draft', 'to_approve', 'approved'];

/** Errors shown above the card: a number just taken, or a state that refuses the save. */
const TOP_ERRORS = ['number', 'state'] as const;

function formData(order: PoPageOrder | null): OrderData {
    return {
        supplier_id: order?.supplier.value ?? null,
        expected_date: order?.expectedDate ?? '',
        notes: order?.notes ?? '',
        lines: order?.lines.map(draftOf) ?? [],
    };
}

/** The steps of the status bar: the usual way through, or where a cancelled PO ended. */
function statusSteps(state: PoState): StatusStep[] {
    if (state === 'cancelled') {
        return [
            { value: 'draft', label: 'Draft' },
            { value: 'cancelled', label: 'Cancelled' },
        ];
    }
    return [
        { value: 'draft', label: 'Draft' },
        { value: 'to_approve', label: 'To approve' },
        { value: 'approved', label: 'Approved' },
        state === 'partially_received'
            ? { value: 'partially_received', label: 'Partially received' }
            : { value: 'received', label: 'Received' },
    ];
}

export default function PurchaseOrderForm(props: Props) {
    const { company, order } = props;
    const base = `/${company.code}/purchase-orders`;
    const title = order ? order.number : 'New purchase order';
    const listHref = useBackToList(base);

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]} listHref={listHref}>
            {/* A new form state per PO and per state: after creating, the page opens on the saved PO,
                and a state change (Cancel, approval steps) starts again from the server's data. */}
            <PurchaseOrderRecord
                key={order ? `${order.id}-${order.state}` : 'new'}
                {...props}
                base={base}
                title={title}
            />
        </AppLayout>
    );
}

function PurchaseOrderRecord(props: Props & { base: string; title: string }) {
    const { company, order, units, can, approval, base, title } = props;
    const confirm = useConfirm();
    const [asking, setAsking] = useState(false);
    const [cancelling, setCancelling] = useState(false);
    const [cancelRunning, setCancelRunning] = useState(false);
    const [approvalRunning, setApprovalRunning] = useState(false);
    const [draftRunning, setDraftRunning] = useState(false);
    const [closureRunning, setClosureRunning] = useState(false);
    const form = useForm<OrderData>(formData(order));
    const errors = form.errors as Partial<Record<string, string>>;

    const state: PoState = order?.state ?? 'draft';
    const linesEditable = order ? can.edit && LINES_EDITABLE.includes(state) : can.create;
    const headerEditable = order ? can.edit && HEADER_EDITABLE.includes(state) : can.create;
    const dateEditable = headerEditable && state !== 'received';

    // What the totals were when the page loaded or last saved: no preview is asked for them.
    const saved = useMemo(
        () => ({
            lines: order?.lines.map(draftOf) ?? [],
            totals: {
                lines: order?.lines.map((line) => line.lineTotal) ?? [],
                untaxedTotal: order?.untaxedTotal ?? '0.00',
                total: order?.total ?? '0.00',
            } satisfies PoTotalsPreview,
        }),
        [order],
    );
    const preview = useTotalsPreview(`${base}/totals`, form.data.lines, linesEditable, saved);

    const showUnplacedError = (all: Record<string, string>) => {
        const placed = (field: string) =>
            field.startsWith('lines') || ['supplier_id', 'expected_date', 'notes', ...TOP_ERRORS].includes(field);
        const unplaced = Object.entries(all).find(([field]) => !placed(field));
        if (unplaced) toast.error(unplaced[1]);
    };

    const saveOrder = (): Promise<SaveResult> => {
        form.transform((data) => {
            const header = { expected_date: data.expected_date || null, notes: data.notes || null };
            return linesEditable
                ? { ...header, supplier_id: data.supplier_id, lines: linesPayload(data.lines) }
                : header;
        });
        if (!order) {
            return submitPart(
                (options) => form.post(base, options),
                {
                    onSuccess: () => form.setDefaults(),
                    onError: showUnplacedError,
                },
                form,
            );
        }
        return submitPart(
            (options) => form.put(`${base}/${order.id}`, options),
            {
                preserveScroll: true,
                // The server gives new lines their ids and recalculates the totals: start again from it.
                onSuccess: (page) => {
                    const next = formData((page.props as unknown as Props).order);
                    form.setData(next);
                    form.setDefaults(next);
                },
                onError: showUnplacedError,
            },
            form,
        );
    };

    // The server sent a newer PO without a state change (an approval step refused as stale, someone
    // else's save): with no edits here, show it, so the next step acts on what is on screen.
    const version = approval?.version;
    const shownVersion = useRef(version);
    useEffect(() => {
        if (version === shownVersion.current) return;
        shownVersion.current = version;
        if (!form.isDirty && !form.processing) {
            const next = formData(order);
            form.setData(next);
            form.setDefaults(next);
        }
    }, [version, order, form]);

    // A step besides Save (an approval step, Back to draft, Cancel): Save, the fields and the menu wait.
    const stepRunning = cancelRunning || approvalRunning || draftRunning || closureRunning;
    const record = useRecordSave(
        [{ form, editable: linesEditable || headerEditable, always: !order, save: saveOrder }],
        { waiting: stepRunning },
    );
    const busy = record.running || stepRunning;
    const save = () => {
        if (!stepRunning) void record.save();
    };
    useSaveShortcut(save, record.dirty && !busy);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    const fillIn = async (productId: number): Promise<PoLineDefaults | null> => {
        if (form.data.supplier_id === null) return null;
        const query = new URLSearchParams({
            supplier_id: String(form.data.supplier_id),
            product_id: String(productId),
        });
        try {
            const response = await fetch(`${base}/line-defaults?${query}`, {
                headers: { Accept: 'application/json' },
                credentials: 'same-origin',
            });
            if (!response.ok) throw new Error(`Fill-in failed with ${response.status}`);
            return (await response.json()) as PoLineDefaults;
        } catch {
            toast.error('The product’s unit and price didn’t load. Pick it again.');
            return null;
        }
    };

    const menuItems: RecordMenuItem[] = order
        ? [
              {
                  key: 'ask-to-check',
                  label: 'Ask to check',
                  icon: UserCheckIcon,
                  onSelect: () => setAsking(true),
              },
              ...(can.edit && state === 'approved'
                  ? [
                        {
                            key: 'back-to-draft',
                            label: 'Back to draft',
                            icon: Undo2Icon,
                            disabled: record.dirty,
                            hint: record.dirty ? SAVE_FIRST : undefined,
                            onSelect: async () => {
                                const confirmed = await confirm({
                                    title: `Set ${order.number} back to draft?`,
                                    description:
                                        'Its supplier and lines can change again, and it needs approving again before it’s ordered.',
                                    confirmLabel: 'Back to draft',
                                });
                                if (!confirmed) return;
                                router.post(
                                    `${base}/${order.id}/draft`,
                                    {},
                                    {
                                        preserveScroll: true,
                                        onStart: () => setDraftRunning(true),
                                        onFinish: () => setDraftRunning(false),
                                        onHttpException: (response) => {
                                            toast.error(approvalError(response.status));
                                            return false;
                                        },
                                        onNetworkError: () => {
                                            toast.error(approvalError(0));
                                            return false;
                                        },
                                        onError: (errors) => toast.error(Object.values(errors)[0]),
                                    },
                                );
                            },
                        },
                    ]
                  : []),
              ...(can.edit && state === 'partially_received'
                  ? [
                        {
                            key: 'no-backorder',
                            label: 'No backorder',
                            icon: PackageXIcon,
                            disabled: record.dirty,
                            hint: record.dirty ? SAVE_FIRST : undefined,
                            onSelect: async () => {
                                const confirmed = await confirm({
                                    title: `No backorder for ${order.number}?`,
                                    description: <BackorderSummary order={order} />,
                                    confirmLabel: 'No backorder',
                                });
                                if (!confirmed) return;
                                router.post(
                                    `${base}/${order.id}/closure`,
                                    {},
                                    {
                                        preserveScroll: true,
                                        onStart: () => setClosureRunning(true),
                                        onFinish: () => setClosureRunning(false),
                                        onHttpException: (response) => {
                                            toast.error(approvalError(response.status));
                                            return false;
                                        },
                                        onNetworkError: () => {
                                            toast.error(approvalError(0));
                                            return false;
                                        },
                                        onError: (errors) => toast.error(Object.values(errors)[0]),
                                    },
                                );
                            },
                        },
                    ]
                  : []),
              ...(can.cancel && CANCELLABLE.includes(state)
                  ? [
                        {
                            key: 'cancel',
                            label: 'Cancel',
                            icon: BanIcon,
                            variant: 'destructive' as const,
                            onSelect: () => setCancelling(true),
                        },
                    ]
                  : []),
          ]
        : [];

    const totals = preview.totals;
    const lineTotals = form.data.lines.map((_, index) => (preview.stale ? null : (totals?.lines[index] ?? null)));
    const total = { amount: totals?.total ?? null, stale: preview.stale, failed: preview.failed };
    const topErrors = TOP_ERRORS.map((field) => errors[field]).filter(Boolean);

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={order && <span>{order.supplier.label}</span>}
                    actions={
                        <>
                            {(linesEditable || headerEditable) && (
                                <SaveActions
                                    isNew={!order}
                                    dirty={record.dirty}
                                    running={record.running}
                                    waiting={stepRunning}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {order && can.receive && (
                                <ReceiveButton
                                    href={`${base}/${order.id}/receipts/create`}
                                    disabled={busy || record.dirty}
                                    hint={record.dirty ? SAVE_FIRST : null}
                                />
                            )}
                            {order && <RecordMenu disabled={busy} items={menuItems} />}
                            {order && (
                                <AskToCheckDialog
                                    type="purchase_order"
                                    id={order.id}
                                    label={order.number}
                                    noun="purchase order"
                                    open={asking}
                                    onOpenChange={setAsking}
                                />
                            )}
                            {order && (
                                <CancelDialog
                                    url={`${base}/${order.id}/cancellation`}
                                    number={order.number}
                                    waiting={state === 'to_approve'}
                                    open={cancelling}
                                    onOpenChange={setCancelling}
                                    onRunningChange={setCancelRunning}
                                />
                            )}
                        </>
                    }
                    pager={order && <RecordPager path={base} />}
                />
            }
            aside={
                order && (
                    <HistoryPanel
                        history={props.history}
                        notes={props.notes}
                        notesOn={{ type: 'purchase_order', id: order.id }}
                        timeZone={company.timezone}
                        saving={record.running}
                    />
                )
            }
        >
            {/* A cancelled PO has moved on: no approval bar (a received one keeps "Approved by"). */}
            {order && approval && state !== 'cancelled' && (
                <ApprovalBar
                    type="purchase_order"
                    id={order.id}
                    url={`${base}/${order.id}/approval`}
                    label={order.number}
                    noun="purchase order"
                    bar={approval}
                    dirty={record.dirty}
                    running={record.running || cancelRunning || draftRunning || closureRunning}
                    onRunningChange={setApprovalRunning}
                />
            )}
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
                <CardHeader className={RECORD_CARD_HEADER}>
                    <div className="flex flex-wrap items-center justify-between gap-3">
                        <StatusBar steps={statusSteps(state)} current={state} />
                        <div className="flex flex-wrap items-center gap-2">
                            {order?.lateDays != null && (
                                <Badge variant="outline" className="text-destructive tabular-nums">
                                    Late by {order.lateDays} {order.lateDays === 1 ? 'day' : 'days'}
                                </Badge>
                            )}
                            {order && !linesEditable && !headerEditable && (
                                <Badge variant="outline">
                                    <LockIcon data-icon="inline-start" />
                                    View only
                                </Badge>
                            )}
                            <UnsavedBadge show={form.isDirty} />
                        </div>
                    </div>
                </CardHeader>
                <form onSubmit={submit}>
                    <fieldset disabled={busy} className="contents">
                        <CardContent className="@container flex flex-col gap-4">
                            {/* With facts (a saved PO) the fields stack on the left and the facts sit on the right. */}
                            <div
                                className={cn(
                                    'grid items-start gap-x-8 gap-y-6',
                                    order && '@2xl:grid-cols-[minmax(0,1fr)_minmax(0,20rem)]',
                                )}
                            >
                                <div className={cn('grid gap-4', order ? 'max-w-md' : 'max-w-3xl sm:grid-cols-2')}>
                                    <Field data-invalid={!!errors.supplier_id}>
                                        <FieldLabel htmlFor="supplier_id">Supplier</FieldLabel>
                                        <RecordPicker
                                            id="supplier_id"
                                            searchUrl={`/${company.code}/contacts/search?role=supplier`}
                                            selectedOption={order?.supplier ?? null}
                                            value={form.data.supplier_id}
                                            onChange={(value) =>
                                                form.setData((data) => ({
                                                    ...data,
                                                    supplier_id: value,
                                                    lines:
                                                        value === data.supplier_id
                                                            ? data.lines
                                                            : withSupplierChanged(data.lines),
                                                }))
                                            }
                                            placeholder="Search suppliers"
                                            disabled={!linesEditable || busy}
                                            invalid={!!errors.supplier_id}
                                        />
                                        <FieldError>{errors.supplier_id}</FieldError>
                                    </Field>
                                    <Field data-invalid={!!errors.expected_date}>
                                        <FieldLabel htmlFor="expected_date">Expected date</FieldLabel>
                                        <DateField
                                            id="expected_date"
                                            value={form.data.expected_date}
                                            onChange={(value) => form.setData('expected_date', value)}
                                            disabled={!dateEditable}
                                            aria-invalid={!!errors.expected_date || undefined}
                                        />
                                        {!order && (
                                            <FieldDescription>Empty: today plus the longest lead time</FieldDescription>
                                        )}
                                        {dateEditable && CHANGEABLE_AFTER_APPROVAL.includes(state) && (
                                            <FieldDescription>Can still change after approval</FieldDescription>
                                        )}
                                        <FieldError>{errors.expected_date}</FieldError>
                                    </Field>
                                </div>
                                {order && <OrderFacts order={order} company={company} />}
                            </div>
                            <NotesField company={company} form={form} editable={headerEditable} />
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
                <fieldset disabled={busy} className="contents">
                    <LinesTable
                        lines={form.data.lines}
                        onChange={(update) => form.setData((data) => ({ ...data, lines: update(data.lines) }))}
                        units={units}
                        productSearchUrl={`/${company.code}/products/search`}
                        fillIn={fillIn}
                        editable={linesEditable}
                        disabled={busy}
                        addBlockedBy={form.data.supplier_id === null ? 'Pick the supplier first' : null}
                        currency={company.currency}
                        lineTotals={lineTotals}
                        total={total}
                        errors={errors}
                        maxLines={MAX_LINES}
                        received={
                            order?.received
                                ? Object.fromEntries(order.lines.map((line) => [line.id, line.receivedQuantity]))
                                : null
                        }
                    />
                </fieldset>
            </Card>
        </RecordPage>
    );
}

type OrderFormHandle = ReturnType<typeof useForm<OrderData>>;

/**
 * Who created, approved, cancelled or closed the PO, and its receipts: read-only pairs beside the
 * header fields.
 */
function OrderFacts({ order, company }: { order: PoPageOrder; company: Company }) {
    const receipts = order.receipts ?? [];
    const facts: { label: string; value: React.ReactNode; empty?: boolean }[] = [
        {
            label: 'Created by',
            value: `${order.createdBy ?? 'System'}, ${formatDate(order.createdAt, company.timezone)}`,
        },
        {
            label: 'Approved at',
            value: order.approvedAt ? formatDateTime(order.approvedAt, company.timezone) : 'Not approved yet',
            empty: !order.approvedAt,
        },
        ...(order.cancelledAt
            ? [
                  {
                      label: 'Cancelled',
                      value: `${formatDateTime(order.cancelledAt, company.timezone)} by ${order.cancelledBy ?? 'System'}${order.cancelReason ? `: ${order.cancelReason}` : ''}`,
                  },
              ]
            : []),
        ...(receipts.length > 0
            ? [
                  {
                      label: 'Receipts',
                      value: (
                          <ul className="flex flex-wrap gap-x-3 gap-y-1">
                              {receipts.map((receipt) => (
                                  <li key={receipt.id}>
                                      <Link
                                          href={`/${company.code}/receipts/${receipt.id}`}
                                          className="underline-offset-4 hover:underline"
                                          title={`Received ${formatDateTime(receipt.receivedAt, company.timezone)}`}
                                      >
                                          {receipt.number}
                                      </Link>
                                  </li>
                              ))}
                          </ul>
                      ),
                  },
              ]
            : []),
        ...(order.closedAt
            ? [
                  {
                      label: 'No backorder',
                      value: `${formatDateTime(order.closedAt, company.timezone)} by ${order.closedBy ?? 'System'}`,
                  },
              ]
            : []),
    ];

    return (
        <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-6 gap-y-2 text-sm">
            {facts.map((fact) => (
                <div key={fact.label} className="contents">
                    <dt className="text-muted-foreground">{fact.label}</dt>
                    <dd className={cn('tabular-nums', fact.empty && 'text-muted-foreground')}>{fact.value}</dd>
                </div>
            ))}
        </dl>
    );
}

/**
 * The PO's own notes (this company only), at the top so they're seen at once. Read-only, they show
 * as plain text, and not at all when there are none. Saving locks them through the header's fieldset.
 */
function NotesField({ company, form, editable }: { company: Company; form: OrderFormHandle; editable: boolean }) {
    if (!editable) {
        if (!form.data.notes.trim()) return null;
        return (
            <div className="flex max-w-3xl flex-col gap-1 text-sm">
                <span className="text-muted-foreground" id="po-notes-label">
                    Notes
                </span>
                <p className="whitespace-pre-line" aria-labelledby="po-notes-label">
                    {form.data.notes}
                </p>
            </div>
        );
    }

    return (
        <Field data-invalid={!!form.errors.notes} className="max-w-3xl">
            <FieldLabel htmlFor="notes">Notes</FieldLabel>
            <Textarea
                id="notes"
                value={form.data.notes}
                onChange={(event) => form.setData('notes', event.target.value)}
                aria-invalid={!!form.errors.notes || undefined}
                maxLength={2000}
                rows={2}
                className="min-h-14"
            />
            <FieldDescription>Only {company.name} sees these</FieldDescription>
            <FieldError>{form.errors.notes}</FieldError>
        </Field>
    );
}

/**
 * Receive (`purchase-orders:receive`): opens the Receive page. While the page has unsaved changes it
 * stays disabled, still focusable and hoverable, so its tooltip can say why.
 */
function ReceiveButton({ href, disabled, hint }: { href: string; disabled: boolean; hint: string | null }) {
    if (!disabled) {
        return (
            <Button variant="outline" nativeButton={false} render={<Link href={href} />}>
                Receive
            </Button>
        );
    }
    if (!hint)
        return (
            <Button type="button" variant="outline" disabled>
                Receive
            </Button>
        );

    return (
        <Tooltip>
            <TooltipTrigger
                render={
                    <Button
                        type="button"
                        variant="outline"
                        disabled
                        focusableWhenDisabled
                        className="aria-disabled:opacity-50"
                    />
                }
            >
                Receive
            </TooltipTrigger>
            <TooltipContent>{hint}</TooltipContent>
        </Tooltip>
    );
}

/** No backorder's confirm: what won't come, line by line ("4 Box of 100 Hex bolt M8"). */
function BackorderSummary({ order }: { order: PoPageOrder }) {
    const lines = order.backorder ?? [];

    return (
        <span className="flex flex-col gap-2">
            <span>
                {order.number} is marked received with what came so far. These won’t come, and Forecast drops them:
            </span>
            {lines.length > 0 && (
                <span className="flex flex-col gap-0.5 text-foreground">
                    {lines.map((line, index) => (
                        <span key={index} className="tabular-nums">
                            {formatQuantity(line.quantity)} {line.unitName} {line.product}
                        </span>
                    ))}
                </span>
            )}
        </span>
    );
}

/** Cancel with an optional reason. Final: the PO keeps its number and never changes again. */
function CancelDialog({
    url,
    number,
    waiting,
    open,
    onOpenChange,
    onRunningChange,
}: {
    url: string;
    number: string;
    /** Waiting for approval: its request is withdrawn too. */
    waiting: boolean;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Told when the cancel starts and ends, so Ctrl/⌘+S waits for it. */
    onRunningChange: (running: boolean) => void;
}) {
    const form = useForm<{ reason: string }>({ reason: '' });

    const close = (next: boolean) => {
        if (form.processing) return;
        if (!next) form.resetAndClearErrors();
        onOpenChange(next);
    };

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ reason: data.reason.trim() || null }));
        form.post(url, {
            preserveScroll: true,
            onStart: () => onRunningChange(true),
            onFinish: () => onRunningChange(false),
            onSuccess: () => close(false),
            onError: (errors) => {
                if (!errors.reason) toast.error(Object.values(errors)[0]);
            },
        });
    };

    return (
        <Dialog open={open} onOpenChange={close}>
            <DialogContent>
                <form onSubmit={submit} className="flex flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>Cancel {number}?</DialogTitle>
                        <DialogDescription>
                            Cancelling is final. The purchase order keeps its number and can’t be edited again.
                            {waiting &&
                                ' Its approval request is withdrawn, and the approvers’ notifications are cleared.'}
                        </DialogDescription>
                    </DialogHeader>
                    <Field data-invalid={!!form.errors.reason}>
                        <FieldLabel htmlFor="cancel_reason">Reason</FieldLabel>
                        <Textarea
                            id="cancel_reason"
                            value={form.data.reason}
                            onChange={(event) => form.setData('reason', event.target.value)}
                            maxLength={1000}
                            rows={3}
                            placeholder="Optional"
                        />
                        <FieldError>{form.errors.reason}</FieldError>
                    </Field>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => close(false)} disabled={form.processing}>
                            Keep
                        </Button>
                        <Button type="submit" variant="destructive" disabled={form.processing}>
                            {form.processing && <Spinner aria-hidden="true" data-icon="inline-start" />}
                            Cancel purchase order
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
