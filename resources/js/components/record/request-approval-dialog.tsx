import { useForm } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { toast } from 'sonner';

import { RecordPicker } from '@/components/fields/record-picker';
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
import { Textarea } from '@/components/ui/textarea';
import { useCompany } from '@/hooks/use-company';
import { APPROVAL_NOTE_MAX_CHARS, approvalError, approvalNoteLength, approversUrl } from '@/lib/approvals';
import { cn } from '@/lib/utils';
import type { ApprovableType, ApprovalReason, Approver } from '@/types/purchasing';

interface Props {
    type: ApprovableType;
    id: number;
    /** The approval's URL, such as `/alpha/purchase-orders/12/approval`: requesting is a `POST`. Errors come back in the
     * named form `approval` (`errorBag: 'approval'`): each verb's handler takes an input struct with
     * `#[validate(form = "approval")]` (an empty one for `DELETE`), so they never mix with the page's
     * own form errors. */
    url: string;
    /** The document's number, such as "PO2600012". */
    label: string;
    /** "purchase order". */
    noun: string;
    /** Why the viewer can't approve it themselves, in their words. */
    reasons: ApprovalReason[];
    /** The document's version the page shows (`ApprovalBarData.version`): a stale page is refused. */
    version: string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Told when the request starts and ends, so the page waits for it. */
    onRunningChange?: (running: boolean) => void;
}

interface RequestData {
    note: string;
    approver_id: number | null;
    version: string;
}

/**
 * Request approval: everyone in the company who could approve it gets a notification, or only
 * the person picked (anyone who could approve it may still decide). The note is optional. The
 * dialog stays mounted; each opening starts an empty form and loads the approvers again.
 */
export function RequestApprovalDialog({ open, onOpenChange, ...props }: Props) {
    const [opened, setOpened] = useState(0);
    const [wasOpen, setWasOpen] = useState(open);
    if (open !== wasOpen) {
        setWasOpen(open);
        if (open) setOpened((count) => count + 1);
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                {open && <RequestForm key={opened} {...props} onClose={() => onOpenChange(false)} />}
            </DialogContent>
        </Dialog>
    );
}

interface Approvers {
    approvers: Approver[];
    loading: boolean;
    failed: boolean;
}

/** Who the request may pick, asked once per opening. JSON, so a signed-out user gets a 401. */
function useApprovers(url: string): Approvers {
    const [state, setState] = useState<Approvers>({ approvers: [], loading: true, failed: false });

    useEffect(() => {
        const controller = new AbortController();
        void (async () => {
            try {
                const response = await fetch(url, {
                    headers: { Accept: 'application/json' },
                    credentials: 'same-origin',
                    signal: controller.signal,
                });
                if (!response.ok) {
                    throw new Error(`Loading the approvers failed with ${response.status}`);
                }
                setState({ approvers: (await response.json()) as Approver[], loading: false, failed: false });
            } catch {
                if (!controller.signal.aborted) {
                    setState({ approvers: [], loading: false, failed: true });
                }
            }
        })();

        return () => controller.abort();
    }, [url]);

    return state;
}

function RequestForm({
    type,
    id,
    url,
    label,
    noun,
    reasons,
    version,
    onRunningChange,
    onClose,
}: Omit<Props, 'open' | 'onOpenChange'> & { onClose: () => void }) {
    const company = useCompany();
    const { approvers, loading, failed } = useApprovers(approversUrl(company.code, type, id));
    const people = approvers.map((approver) => ({ value: approver.id, label: approver.name }));
    const form = useForm<RequestData>({ note: '', approver_id: null, version });
    const length = approvalNoteLength(form.data.note);
    const tooLong = length > APPROVAL_NOTE_MAX_CHARS;
    const nobody = !loading && !failed && people.length === 0;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (form.processing || tooLong) return;

        let refused = false;
        const refuse = (message: string) => {
            refused = true;
            toast.error(message);
            return false;
        };
        form.post(url, {
            preserveScroll: true,
            errorBag: 'approval',
            onStart: () => onRunningChange?.(true),
            onFinish: () => onRunningChange?.(false),
            onHttpException: (response) => refuse(approvalError(response.status)),
            onNetworkError: () => refuse(approvalError(0)),
            onError: (errors) => {
                if (errors.approval) toast.error(errors.approval);
            },
            onSuccess: () => {
                if (!refused) onClose();
            },
        });
    };

    return (
        <>
            <DialogHeader>
                <DialogTitle>Request approval for {label}</DialogTitle>
                <DialogDescription>
                    {reasons.length > 0 ? `${reasons.map((reason) => reason.text).join(' · ')}. ` : ''}
                    It stays read-only until someone approves or refuses it.
                </DialogDescription>
            </DialogHeader>
            <form onSubmit={submit} className="grid gap-4">
                <Field data-invalid={!!form.errors.approver_id}>
                    <FieldLabel htmlFor="request-approval-approver">Approver (optional)</FieldLabel>
                    <RecordPicker
                        id="request-approval-approver"
                        options={people}
                        value={form.data.approver_id}
                        onChange={(value) => form.setData('approver_id', value)}
                        placeholder={loading ? 'Loading approvers…' : 'Everyone who can approve it'}
                        emptyText="Nobody by that name can approve it."
                        disabled={loading || failed || nobody}
                        invalid={!!form.errors.approver_id}
                    />
                    {failed && <FieldError>Loading the approvers failed. Close and try again.</FieldError>}
                    {nobody ? (
                        <FieldDescription>
                            Nobody in {company.name} can approve this {noun}. It waits for a super admin.
                        </FieldDescription>
                    ) : (
                        <FieldDescription>Leave it empty to notify everyone who can approve it.</FieldDescription>
                    )}
                    <FieldError>{form.errors.approver_id}</FieldError>
                </Field>
                <Field data-invalid={!!form.errors.note || tooLong}>
                    <FieldLabel htmlFor="request-approval-note">Note (optional)</FieldLabel>
                    <Textarea
                        id="request-approval-note"
                        value={form.data.note}
                        rows={3}
                        onChange={(event) => form.setData('note', event.target.value)}
                        aria-invalid={!!form.errors.note || tooLong}
                        aria-describedby="request-approval-count"
                    />
                    <FieldDescription
                        id="request-approval-count"
                        className={cn('text-right tabular-nums', tooLong && 'text-destructive')}
                    >
                        {length}/{APPROVAL_NOTE_MAX_CHARS}
                    </FieldDescription>
                    <FieldError>{form.errors.note}</FieldError>
                </Field>
                <DialogFooter>
                    <Button type="button" variant="outline" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button type="submit" disabled={form.processing || loading || tooLong}>
                        Request approval
                    </Button>
                </DialogFooter>
            </form>
        </>
    );
}
