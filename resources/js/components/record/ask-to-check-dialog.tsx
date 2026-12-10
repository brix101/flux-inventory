import { useForm, usePage } from '@inertiajs/react';
import { useState } from 'react';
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
import { useRecordViewers } from '@/hooks/use-record-viewers';
import { CHECK_MESSAGE_MAX_CHARS, checkMessageLength, checkRequestError } from '@/lib/check-requests';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';
import type { NoteRecordType } from '@/types/notes';

interface Props {
    type: NoteRecordType;
    id: number;
    /** The record's name, such as "Hex bolt M8". */
    label: string;
    /** What the record is, for "Nobody else … can see this product". */
    noun: string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}

interface CheckRequestData {
    type: NoteRecordType;
    id: number;
    user_id: number | null;
    message: string;
}

/**
 * Ask to check: one of this company's people who can view the record, never yourself, and an
 * optional message. It becomes a note in the record's history and a notification for them. The
 * dialog stays mounted, so closing it gives the focus back to the "⋯" button; each opening starts
 * an empty form.
 */
export function AskToCheckDialog({ open, onOpenChange, ...record }: Props) {
    const [opened, setOpened] = useState(0);
    const [wasOpen, setWasOpen] = useState(open);
    if (open !== wasOpen) {
        setWasOpen(open);
        if (open) setOpened((count) => count + 1);
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <AskToCheckForm key={opened} {...record} open={open} onClose={() => onOpenChange(false)} />
            </DialogContent>
        </Dialog>
    );
}

function AskToCheckForm({
    type,
    id,
    label,
    noun,
    open,
    onClose,
}: Omit<Props, 'onOpenChange'> & { onClose: () => void }) {
    const company = useCompany();
    const me = usePage<SharedProps>().props.auth.user?.id;
    // Only while open: the record page doesn't ask for its viewers until someone wants to ask.
    const { viewers, loading, failed } = useRecordViewers(type, id, open);
    const people = viewers
        .filter((viewer) => viewer.id !== me)
        .map((viewer) => ({ value: viewer.id, label: viewer.name }));
    const form = useForm<CheckRequestData>({ type, id, user_id: null, message: '' });
    const length = checkMessageLength(form.data.message);
    const tooLong = length > CHECK_MESSAGE_MAX_CHARS;
    const nobody = !loading && !failed && people.length === 0;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        if (form.processing || form.data.user_id === null || tooLong) return;

        // A refusal with no field (429, 403, 404, a server or network error) is a toast, and the
        // record page stays as it is, with its unsaved edits; the dialog stays open.
        let refused = false;
        const refuse = (message: string) => {
            refused = true;
            toast.error(message);
            return false;
        };
        form.post(`/${company.code}/check-requests`, {
            preserveScroll: true,
            // Never cancels, nor is cancelled by, the record's own Save.
            async: true,
            // The record page's own forms have fields too: this one's errors come back under its name.
            errorBag: 'check_request',
            // Only the timeline changes; the page's forms keep what is being typed in them.
            only: ['notes'],
            onHttpException: (response) => refuse(checkRequestError(response.status)),
            onNetworkError: () => refuse(checkRequestError(0)),
            onSuccess: () => {
                if (!refused) onClose();
            },
        });
    };

    return (
        <>
            <DialogHeader>
                <DialogTitle>Ask to check {label}</DialogTitle>
                <DialogDescription>
                    They get a notification, and the request shows in this {noun}’s history in {company.name}.
                </DialogDescription>
            </DialogHeader>
            <form onSubmit={submit} className="grid gap-4">
                <Field data-invalid={!!form.errors.user_id}>
                    <FieldLabel htmlFor="ask-to-check-person">Person</FieldLabel>
                    <RecordPicker
                        id="ask-to-check-person"
                        options={people}
                        value={form.data.user_id}
                        onChange={(value) => form.setData('user_id', value)}
                        placeholder={loading ? 'Loading people…' : 'Search people…'}
                        emptyText="Nobody by that name can see it."
                        disabled={loading || failed || nobody}
                        invalid={!!form.errors.user_id}
                    />
                    {failed && <FieldError>Loading the people failed. Close and try again.</FieldError>}
                    {nobody && (
                        <FieldDescription>
                            Nobody else in {company.name} can see this {noun}.
                        </FieldDescription>
                    )}
                    <FieldError>{form.errors.user_id}</FieldError>
                </Field>
                <Field data-invalid={!!form.errors.message || tooLong}>
                    <FieldLabel htmlFor="ask-to-check-message">Message (optional)</FieldLabel>
                    <Textarea
                        id="ask-to-check-message"
                        value={form.data.message}
                        rows={3}
                        onChange={(event) => form.setData('message', event.target.value)}
                        aria-invalid={!!form.errors.message || tooLong}
                        aria-describedby="ask-to-check-count"
                    />
                    <FieldDescription
                        id="ask-to-check-count"
                        className={cn('text-right tabular-nums', tooLong && 'text-destructive')}
                    >
                        {length}/{CHECK_MESSAGE_MAX_CHARS}
                    </FieldDescription>
                    <FieldError>{form.errors.message}</FieldError>
                </Field>
                <DialogFooter>
                    <Button type="button" variant="outline" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button type="submit" disabled={form.processing || form.data.user_id === null || tooLong}>
                        Ask to check
                    </Button>
                </DialogFooter>
            </form>
        </>
    );
}
