import { Link, router, useForm } from '@inertiajs/react';
import { BanIcon, LockIcon, Undo2Icon, UserCheckIcon } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { DateField } from '@/components/fields/date-field';
import { HistoryPanel } from '@/components/history-panel';
import { ApprovalBar } from '@/components/record/approval-bar';
import { AskToCheckDialog } from '@/components/record/ask-to-check-dialog';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, type RecordMenuItem } from '@/components/record/record-menu';
import { RecordPager, useBackToList } from '@/components/record/record-pager';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { StatusBar } from '@/components/record/status-bar';
import { RequisitionLinesTable } from '@/components/requisitions/lines-table';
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
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useCan } from '@/hooks/use-can';
import { useRecordSave } from '@/hooks/use-record-save';
import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { AppLayout } from '@/layouts/app-layout';
import { approvalError } from '@/lib/approvals';
import { formatDate, formatDateTime } from '@/lib/history';
import { submitPart, type SaveResult } from '@/lib/record-save';
import {
    afterNewVersion,
    MAX_REQUISITION_LINES,
    requisitionEditing,
    requisitionLineDraft,
    requisitionLinesPayload,
    requisitionStatusSteps,
    type RequisitionLineDraft,
} from '@/lib/requisition-lines';
import { cn } from '@/lib/utils';
import type { Company, HistoryEntry } from '@/types';
import type { Note } from '@/types/notes';
import type { ApprovalBarData, PoUnit } from '@/types/purchasing';
import type { RequisitionAbilities, RequisitionPageRequisition, RequisitionState } from '@/types/requisitions';

interface Props {
    company: Company;
    requisition: RequisitionPageRequisition | null;
    units: PoUnit[];
    can: RequisitionAbilities;
    /** The approval bar for the viewer (`approvals::bar`); `null` on a new requisition. */
    approval: ApprovalBarData | null;
    history?: HistoryEntry[];
    /** This company's notes on the requisition (deferred with the history). */
    notes?: Note[];
}

interface RequisitionData {
    /** `YYYY-MM-DD`, or `''` for none. */
    needed_by: string;
    reason: string;
    lines: RequisitionLineDraft[];
    /** The version the page showed: a save from an older page is refused. */
    version: string | null;
}

/** Why a step that reloads the page waits: the edits would be lost. */
const SAVE_FIRST = 'Save or discard your changes first';
/** States Cancel is offered in (a request waiting for approval is withdrawn with it). */
const CANCELLABLE: RequisitionState[] = ['draft', 'to_approve', 'approved'];
/** Errors shown above the card: a number just taken, or a state that refuses the save. */
const TOP_ERRORS = ['number', 'state'] as const;

function formData(requisition: RequisitionPageRequisition | null): RequisitionData {
    return {
        needed_by: requisition?.neededBy ?? '',
        reason: requisition?.reason ?? '',
        lines: requisition?.lines.map(requisitionLineDraft) ?? [],
        version: requisition?.version ?? null,
    };
}

export default function RequisitionForm(props: Props) {
    const { company, requisition } = props;
    const base = `/${company.code}/requisitions`;
    const title = requisition ? requisition.number : 'New requisition';
    const listHref = useBackToList(base);

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]} listHref={listHref}>
            {/* A new form state per requisition and per state: after creating, the page opens on the
                saved one, and a state change (Cancel, Back to draft, approval steps) starts again from the server's data. */}
            <RequisitionRecord
                key={requisition ? `${requisition.id}-${requisition.state}` : 'new'}
                {...props}
                base={base}
                title={title}
            />
        </AppLayout>
    );
}

function RequisitionRecord(props: Props & { base: string; title: string }) {
    const { company, requisition, units, can, approval, base, title } = props;
    const confirm = useConfirm();
    const seesSuppliers = useCan()('suppliers:view');
    const [asking, setAsking] = useState(false);
    const [cancelling, setCancelling] = useState(false);
    const [cancelRunning, setCancelRunning] = useState(false);
    const [draftRunning, setDraftRunning] = useState(false);
    const [approvalRunning, setApprovalRunning] = useState(false);
    const form = useForm<RequisitionData>(formData(requisition));
    const errors = form.errors as Partial<Record<string, string>>;

    const state: RequisitionState | null = requisition?.state ?? null;
    const editing = requisitionEditing(state, can, seesSuppliers);
    const editable = editing.all || editing.suppliersOnly;

    const showUnplacedError = (all: Record<string, string>) => {
        const placed = (field: string) =>
            field.startsWith('lines') || ['needed_by', 'reason', ...TOP_ERRORS].includes(field);
        const unplaced = Object.entries(all).find(([field]) => !placed(field));
        if (unplaced) toast.error(unplaced[1]);
    };

    const saveRequisition = (): Promise<SaveResult> => {
        form.transform((data) => ({
            needed_by: data.needed_by || null,
            reason: data.reason.trim() || null,
            lines: requisitionLinesPayload(data.lines, seesSuppliers),
            version: data.version,
        }));
        if (!requisition) {
            return submitPart(
                (options) => form.post(base, options),
                { onSuccess: () => form.setDefaults(), onError: showUnplacedError },
                form,
            );
        }
        return submitPart(
            (options) => form.put(`${base}/${requisition.id}`, options),
            {
                preserveScroll: true,
                // New lines get their ids and the version moves: start again from the server.
                onSuccess: (page) => {
                    const next = formData((page.props as unknown as Props).requisition);
                    form.setData(next);
                    form.setDefaults(next);
                },
                onError: showUnplacedError,
            },
            form,
        );
    };

    // The server sent a newer requisition without a state change (someone else's save): Discard
    // now lands on it; with no edits here, it shows at once (`afterNewVersion`).
    const version = requisition?.version;
    const shownVersion = useRef(version);
    useEffect(() => {
        if (version === shownVersion.current) return;
        shownVersion.current = version;
        if (form.processing) return;
        const next = afterNewVersion(form.isDirty, form.data, formData(requisition));
        form.setDefaults(next.defaults);
        form.setData(next.data);
    }, [version, requisition, form]);

    // A step besides Save (an approval step, Back to draft, Cancel): Save, the fields and the menu wait.
    const stepRunning = cancelRunning || draftRunning || approvalRunning;
    const record = useRecordSave([{ form, editable, always: !requisition, save: saveRequisition }], {
        waiting: stepRunning,
    });
    const busy = record.running || stepRunning;
    const save = () => {
        if (!stepRunning) void record.save();
    };
    useSaveShortcut(save, record.dirty && !busy);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    const backToDraft = async () => {
        if (!requisition) return;
        const confirmed = await confirm({
            title: `Set ${requisition.number} back to draft?`,
            description: 'Its lines can change again, and it needs approving again before it’s ordered.',
            confirmLabel: 'Back to draft',
        });
        if (!confirmed) return;
        router.post(
            `${base}/${requisition.id}/draft`,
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
    };

    const menuItems: RecordMenuItem[] = requisition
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
                            onSelect: backToDraft,
                        },
                    ]
                  : []),
              ...(can.cancel && state !== null && CANCELLABLE.includes(state)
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

    const topErrors = TOP_ERRORS.map((field) => errors[field]).filter(Boolean);

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    actions={
                        <>
                            {editable && (
                                <SaveActions
                                    isNew={!requisition}
                                    dirty={record.dirty}
                                    running={record.running}
                                    waiting={stepRunning}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {requisition && <RecordMenu disabled={busy} items={menuItems} />}
                            {requisition && (
                                <AskToCheckDialog
                                    type="requisition"
                                    id={requisition.id}
                                    label={requisition.number}
                                    noun="requisition"
                                    open={asking}
                                    onOpenChange={setAsking}
                                />
                            )}
                            {requisition && (
                                <CancelDialog
                                    url={`${base}/${requisition.id}/cancellation`}
                                    number={requisition.number}
                                    waiting={state === 'to_approve'}
                                    open={cancelling}
                                    onOpenChange={setCancelling}
                                    onRunningChange={setCancelRunning}
                                />
                            )}
                        </>
                    }
                    pager={requisition && <RecordPager path={base} />}
                />
            }
            aside={
                requisition && (
                    <HistoryPanel
                        history={props.history}
                        notes={props.notes}
                        notesOn={{ type: 'requisition', id: requisition.id }}
                        timeZone={company.timezone}
                        saving={record.running}
                    />
                )
            }
        >
            {/* A cancelled requisition has moved on: no approval bar (an ordered one keeps "Approved by"). */}
            {requisition && approval && state !== 'cancelled' && (
                <ApprovalBar
                    type="requisition"
                    id={requisition.id}
                    url={`${base}/${requisition.id}/approval`}
                    label={requisition.number}
                    noun="requisition"
                    bar={approval}
                    dirty={record.dirty}
                    running={record.running || cancelRunning || draftRunning}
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
                        <StatusBar steps={requisitionStatusSteps(state ?? 'draft')} current={state ?? 'draft'} />
                        <div className="flex flex-wrap items-center gap-2">
                            {editing.suppliersOnly && <Badge variant="outline">Only suppliers can change</Badge>}
                            {requisition && !editable && (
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
                            <div
                                className={cn(
                                    'grid items-start gap-x-8 gap-y-6',
                                    requisition && '@2xl:grid-cols-[minmax(0,1fr)_minmax(0,20rem)]',
                                )}
                            >
                                <div className="grid max-w-md gap-4">
                                    <Field data-invalid={!!errors.needed_by}>
                                        <FieldLabel htmlFor="needed_by">Needed by</FieldLabel>
                                        <DateField
                                            id="needed_by"
                                            value={form.data.needed_by}
                                            onChange={(value) => form.setData('needed_by', value)}
                                            disabled={!editing.all}
                                            aria-invalid={!!errors.needed_by || undefined}
                                        />
                                        <FieldError>{errors.needed_by}</FieldError>
                                    </Field>
                                    <PurposeField form={form} editable={editing.all} />
                                </div>
                                {requisition && <RequisitionFacts requisition={requisition} company={company} />}
                            </div>
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
                <fieldset disabled={busy} className="contents">
                    <RequisitionLinesTable
                        lines={form.data.lines}
                        onChange={(update) => form.setData((data) => ({ ...data, lines: update(data.lines) }))}
                        units={units}
                        companyCode={company.code}
                        editable={editing.all}
                        suppliersOnly={editing.suppliersOnly}
                        showSuppliers={seesSuppliers}
                        disabled={busy}
                        errors={errors}
                        maxLines={MAX_REQUISITION_LINES}
                    />
                </fieldset>
            </Card>
        </RecordPage>
    );
}

type RequisitionFormHandle = ReturnType<typeof useForm<RequisitionData>>;

/** Why the stock is needed. Read-only, it shows as plain text, and not at all when empty. */
function PurposeField({ form, editable }: { form: RequisitionFormHandle; editable: boolean }) {
    if (!editable) {
        if (!form.data.reason.trim()) return null;
        return (
            <div className="flex flex-col gap-1 text-sm">
                <span className="text-muted-foreground" id="requisition-purpose-label">
                    Purpose
                </span>
                <p className="whitespace-pre-line" aria-labelledby="requisition-purpose-label">
                    {form.data.reason}
                </p>
            </div>
        );
    }

    return (
        <Field data-invalid={!!form.errors.reason}>
            <FieldLabel htmlFor="reason">Purpose</FieldLabel>
            <Textarea
                id="reason"
                value={form.data.reason}
                onChange={(event) => form.setData('reason', event.target.value)}
                aria-invalid={!!form.errors.reason || undefined}
                maxLength={500}
                rows={2}
                className="min-h-14"
                placeholder="Optional"
            />
            <FieldError>{form.errors.reason}</FieldError>
        </Field>
    );
}

/** Who created, approved, ordered or cancelled it, and the POs made from it: read-only pairs. */
function RequisitionFacts({ requisition, company }: { requisition: RequisitionPageRequisition; company: Company }) {
    const zone = company.timezone;
    const facts: { label: string; value: React.ReactNode; empty?: boolean }[] = [
        {
            label: 'Created by',
            value: `${requisition.createdBy ?? 'System'}, ${formatDate(requisition.createdAt, zone)}`,
        },
        {
            label: 'Approved at',
            value: requisition.approvedAt ? formatDateTime(requisition.approvedAt, zone) : 'Not approved yet',
            empty: !requisition.approvedAt,
        },
        ...(requisition.orderedAt
            ? [
                  {
                      label: 'Ordered',
                      value: `${formatDateTime(requisition.orderedAt, zone)} by ${requisition.orderedBy ?? 'System'}`,
                  },
              ]
            : []),
        ...((requisition.purchaseOrders ?? []).length > 0
            ? [
                  {
                      label: 'Purchase orders',
                      value: (
                          <ul className="flex flex-wrap gap-x-3 gap-y-1">
                              {(requisition.purchaseOrders ?? []).map((order) => (
                                  <li key={order.id}>
                                      <Link
                                          href={`/${company.code}/purchase-orders/${order.id}`}
                                          className="underline-offset-4 hover:underline"
                                      >
                                          {order.number}
                                      </Link>
                                  </li>
                              ))}
                          </ul>
                      ),
                  },
              ]
            : []),
        ...(requisition.cancelledAt
            ? [
                  {
                      label: 'Cancelled',
                      value: `${formatDateTime(requisition.cancelledAt, zone)} by ${requisition.cancelledBy ?? 'System'}${requisition.cancelReason ? `: ${requisition.cancelReason}` : ''}`,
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

/** Cancel with an optional reason. Final: the requisition keeps its number and never changes again. */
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
                            Cancelling is final. The requisition keeps its number and can’t be edited again.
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
                            maxLength={500}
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
                            Cancel requisition
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
