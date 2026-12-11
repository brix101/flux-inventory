import { useForm } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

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
import { APPROVAL_NOTE_MAX_CHARS, approvalError, approvalNoteLength } from '@/lib/approvals';
import { cn } from '@/lib/utils';

interface Props {
    /** The approval's URL, such as `/alpha/purchase-orders/12/approval`: refusing is a `PUT`. Errors come back in the
     * named form `approval` (`errorBag: 'approval'`): each verb's handler takes an input struct with
     * `#[validate(form = "approval")]` (an empty one for `DELETE`), so they never mix with the page's
     * own form errors. */
    url: string;
    /** The document's number, such as "PO2600012". */
    label: string;
    /** The open request the page shows: a stale page (withdrawn and asked again since) is refused. */
    approvalId: number;
    /** Who asked, for the description; `null` when the account is gone. */
    requester: string | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Told when the refusal starts and ends, so the page waits for it. */
    onRunningChange?: (running: boolean) => void;
}

interface RefuseData {
    decision: 'refuse';
    decision_note: string;
    approval_id: number;
}

/**
 * Refuse: the reason is required and goes back to the requester, and the document returns to
 * draft showing it until it's asked again. The dialog stays mounted (focus returns to the button);
 * each opening starts an empty form.
 */
export function RefuseDialog({ open, onOpenChange, ...props }: Props) {
    const [opened, setOpened] = useState(0);
    const [wasOpen, setWasOpen] = useState(open);
    if (open !== wasOpen) {
        setWasOpen(open);
        if (open) setOpened((count) => count + 1);
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <RefuseForm key={opened} {...props} onClose={() => onOpenChange(false)} />
            </DialogContent>
        </Dialog>
    );
}

function RefuseForm({
    url,
    label,
    approvalId,
    requester,
    onRunningChange,
    onClose,
}: Omit<Props, 'open' | 'onOpenChange'> & { onClose: () => void }) {
    const form = useForm<RefuseData>({ decision: 'refuse', decision_note: '', approval_id: approvalId });
    const length = approvalNoteLength(form.data.decision_note);
    const tooLong = length > APPROVAL_NOTE_MAX_CHARS;
    const blank = length === 0;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (form.processing || blank || tooLong) return;

        let refused = false;
        const refuse = (message: string) => {
            refused = true;
            toast.error(message);
            return false;
        };
        form.put(url, {
            preserveScroll: true,
            errorBag: 'approval',
            onStart: () => onRunningChange?.(true),
            onFinish: () => onRunningChange?.(false),
            onHttpException: (response) => refuse(approvalError(response.status)),
            onNetworkError: () => refuse(approvalError(0)),
            onError: (errors) => {
                // A step that no longer applies (someone decided first) has no field here.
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
                <DialogTitle>Refuse {label}?</DialogTitle>
                <DialogDescription>
                    It goes back to draft. {requester ?? 'The requester'} gets a notification with your reason, and the
                    draft shows it until approval is requested again.
                </DialogDescription>
            </DialogHeader>
            <form onSubmit={submit} className="grid gap-4">
                <Field data-invalid={!!form.errors.decision_note || tooLong}>
                    <FieldLabel htmlFor="refuse-reason">Reason</FieldLabel>
                    <Textarea
                        id="refuse-reason"
                        value={form.data.decision_note}
                        rows={3}
                        autoFocus
                        onChange={(event) => form.setData('decision_note', event.target.value)}
                        aria-invalid={!!form.errors.decision_note || tooLong}
                        aria-describedby="refuse-reason-count"
                    />
                    <FieldDescription
                        id="refuse-reason-count"
                        className={cn('text-right tabular-nums', tooLong && 'text-destructive')}
                    >
                        {length}/{APPROVAL_NOTE_MAX_CHARS}
                    </FieldDescription>
                    <FieldError>{form.errors.decision_note}</FieldError>
                </Field>
                <DialogFooter>
                    <Button type="button" variant="outline" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button type="submit" variant="destructive" disabled={form.processing || blank || tooLong}>
                        Refuse
                    </Button>
                </DialogFooter>
            </form>
        </>
    );
}
