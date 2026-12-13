import { router } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { RefuseDialog } from '@/components/record/refuse-dialog';
import { RequestApprovalDialog } from '@/components/record/request-approval-dialog';
import { Button } from '@/components/ui/button';
import { useCompany } from '@/hooks/use-company';
import { approvalError, approvalHeadline, approvalReasonsLine } from '@/lib/approvals';
import { formatDateTime } from '@/lib/history';
import { formatMoney } from '@/lib/money';
import { cn } from '@/lib/utils';
import type { ApprovableType, ApprovalBarData } from '@/types/purchasing';

interface Props {
    type: ApprovableType;
    id: number;
    /** The approval's URL, such as `/alpha/purchase-orders/12/approval`: `POST` approves at once or
     * requests, `PUT` decides (`decision: 'approve' | 'refuse'`), `DELETE` withdraws. Errors come back in the
     * named form `approval` (`errorBag: 'approval'`): each verb's handler takes an input struct with
     * `#[validate(form = "approval")]` (an empty one for `DELETE`), so they never mix with the page's
     * own form errors. */
    url: string;
    /** The document's number, such as "PO2600012". */
    label: string;
    /** "purchase order". */
    noun: string;
    bar: ApprovalBarData;
    /** The page has unsaved edits: every step waits, and the bar says why. */
    dirty?: boolean;
    /** The page is saving, or another step on it runs (Cancel, Back to draft): every step waits. */
    running?: boolean;
    /** Told when a step starts and ends, so the page's Save, Ctrl/⌘+S and menu wait for it. */
    onRunningChange?: (running: boolean) => void;
}

/**
 * Where the document stands with its approval, above its card, and the steps the viewer may take:
 * Approve or Request approval on a draft, Approve and Refuse on a waiting one (each when allowed;
 * a requisition's Refuse needs `requisitions:reject`), Withdraw for the requester (or an editor).
 * A refused draft shows the reason until approval is requested again. Shows nothing when there is
 * nothing to say or do.
 *
 * Each step sends what the page showed (the document's `version`, or the open request's
 * `approval_id`), so one taken on a stale page is refused ("... changed since you opened it.
 * Reload.") instead of acting on something the user hasn't seen.
 */
export function ApprovalBar({
    type,
    id,
    url,
    label,
    noun,
    bar,
    dirty = false,
    running = false,
    onRunningChange,
}: Props) {
    const company = useCompany();
    const confirm = useConfirm();
    const [requesting, setRequesting] = useState(false);
    const [refusing, setRefusing] = useState(false);
    const [busy, setBusy] = useState(false);
    const { approval } = bar;
    const open = approval?.state === 'open';
    const refused = approval?.state === 'refused';
    const headline = approvalHeadline(approval, bar.requestedByMe);
    const offersDraftStep = !open && (bar.canApprove || bar.canRequest);
    const offersStep = offersDraftStep || (open && (bar.canDecide || bar.canRefuse || bar.canWithdraw));
    const notReady = !open && !offersDraftStep ? bar.notReady : null;

    if (!headline && !offersDraftStep && !notReady) {
        return null;
    }

    const stepRunning = (next: boolean) => {
        setBusy(next);
        onRunningChange?.(next);
    };

    const visit = (method: 'post' | 'put' | 'delete', data: Record<string, string | number>) => {
        if (busy || dirty || running) return;
        router.visit(url, {
            method,
            data,
            preserveScroll: true,
            errorBag: 'approval',
            onStart: () => stepRunning(true),
            onHttpException: (response) => {
                toast.error(approvalError(response.status));
                return false;
            },
            onNetworkError: () => {
                toast.error(approvalError(0));
                return false;
            },
            onError: (errors) => {
                if (errors.approval) toast.error(errors.approval);
            },
            onFinish: () => stepRunning(false),
        });
    };

    const withdraw = async () => {
        const confirmed = await confirm({
            title: 'Withdraw the request?',
            description: `${label} goes back to draft, and the approvers’ notifications are cleared.`,
            confirmLabel: 'Withdraw',
        });
        if (confirmed && approval) visit('delete', { approval_id: approval.id });
    };

    const locked = busy || dirty || running;
    const reasons = approval && (open || refused) ? approvalReasonsLine(approval) : '';

    return (
        <section
            aria-label="Approval"
            className={cn(
                'flex flex-wrap items-center justify-between gap-x-6 gap-y-3 rounded-lg border px-4 py-3 text-sm',
                refused ? 'border-destructive/30 bg-destructive/5' : 'bg-muted/40',
            )}
        >
            <div className="grid min-w-0 gap-1">
                {headline && approval ? (
                    <>
                        <p className="font-medium">
                            {headline}
                            {refused && approval.decisionNote ? `: ${approval.decisionNote}` : ''}
                            {open && approval.amount && (
                                <span className="font-normal text-muted-foreground tabular-nums">
                                    {' '}
                                    · {formatMoney(approval.amount, company.currency)}
                                </span>
                            )}
                        </p>
                        {open && approval.approver && (
                            <p className="text-muted-foreground">Asked {approval.approver.name}</p>
                        )}
                        {open && reasons && <p className="text-muted-foreground">{reasons}</p>}
                        {open && approval.requestNote && (
                            <p className="break-words whitespace-pre-line">{approval.requestNote}</p>
                        )}
                        {!open && approval.decidedAt && (
                            <p className="text-muted-foreground tabular-nums">
                                {formatDateTime(approval.decidedAt, company.timezone)}
                            </p>
                        )}
                    </>
                ) : notReady ? (
                    <p className="text-muted-foreground">{notReady}</p>
                ) : bar.reasons.length > 0 ? (
                    <p className="text-muted-foreground">
                        Needs approval: {bar.reasons.map((reason) => reason.text).join(' · ')}
                    </p>
                ) : (
                    bar.canApprove && <p className="text-muted-foreground">You can approve this {noun}.</p>
                )}
                {headline && notReady && <p className="text-muted-foreground">{notReady}</p>}
                {dirty && offersStep && <p className="text-muted-foreground">Save or discard your changes first</p>}
            </div>

            <div className="flex shrink-0 flex-wrap gap-2">
                {open && bar.canWithdraw && (
                    <Button variant="outline" disabled={locked} onClick={() => void withdraw()}>
                        Withdraw
                    </Button>
                )}
                {open && bar.canRefuse && (
                    <Button variant="outline" disabled={locked} onClick={() => setRefusing(true)}>
                        Refuse
                    </Button>
                )}
                {open && bar.canDecide && (
                    <Button
                        disabled={locked}
                        onClick={() => approval && visit('put', { decision: 'approve', approval_id: approval.id })}
                    >
                        Approve
                    </Button>
                )}
                {!open && bar.canApprove && (
                    <Button disabled={locked} onClick={() => visit('post', { version: bar.version })}>
                        Approve
                    </Button>
                )}
                {!open && !bar.canApprove && bar.canRequest && (
                    <Button disabled={locked} onClick={() => setRequesting(true)}>
                        Request approval
                    </Button>
                )}
            </div>

            <RequestApprovalDialog
                type={type}
                id={id}
                url={url}
                label={label}
                noun={noun}
                reasons={bar.reasons}
                version={bar.version}
                open={requesting}
                onOpenChange={setRequesting}
                onRunningChange={stepRunning}
            />
            {open && (
                <RefuseDialog
                    url={url}
                    label={label}
                    approvalId={approval.id}
                    requester={approval.requestedBy}
                    open={refusing}
                    onOpenChange={setRefusing}
                    onRunningChange={stepRunning}
                />
            )}
        </section>
    );
}
