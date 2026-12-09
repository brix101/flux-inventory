import type { InertiaFormProps } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { onePartRequest, runInOrder, saveSteps, submitPart, type SaveResult } from '@/lib/record-save';

/** One card of a record page, with its own form and endpoint. */
export interface RecordPart {
    form: { isDirty: boolean; resetAndClearErrors: () => void };
    /** The user may edit it; otherwise its card is read-only and Save skips it. */
    editable: boolean;
    /** Sent even when clean (the Create of a new record). */
    always?: boolean;
    /** Sends the part (asking first when it must) and tells how it ended. */
    save: () => Promise<SaveResult>;
}

/**
 * The one Save of a record page: the changed parts the user may edit, the shared one first, each
 * request after the previous one finished (Inertia would cancel a visit still running). `running`
 * covers the "every company" confirm and the gap between the two requests, not only a request;
 * pages turn their cards and header buttons off while it's true.
 */
export function useRecordSave(parts: RecordPart[]) {
    const running = useRef(false);
    const [busy, setBusy] = useState(false);
    const dirty = parts.some((part) => part.editable && part.form.isDirty);

    const save = async () => {
        if (running.current) return;
        const steps = saveSteps(parts.map((part) => ({ ...part, dirty: part.form.isDirty })));
        if (steps.length === 0) return;
        // The cards are off while saving, which takes the focus from the field ⌘S was pressed in.
        const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
        running.current = true;
        setBusy(true);
        try {
            await runInOrder(steps.map((step) => step.save));
        } finally {
            running.current = false;
            setBusy(false);
            // After React re-enables the cards.
            setTimeout(() => {
                const lost = document.activeElement === null || document.activeElement === document.body;
                if (lost && focused?.isConnected) focused.focus();
            });
        }
    };

    /** Back to what was loaded or last saved, errors cleared, on every card. */
    const discard = () => parts.forEach((part) => part.form.resetAndClearErrors());

    return { save, discard, dirty, running: busy };
}

interface OnePartOptions<T> {
    /** The user may create (new record) or edit it; otherwise there's nothing to save. */
    editable: boolean;
    /** Where Create posts; the server redirects to the new record. */
    createUrl: string;
    /** Where Save puts; `null` on a new record. */
    updateUrl: string | null;
    /** After a Save, with what was sent (now the form's defaults). */
    onSaved?: (sent: T) => void;
    /** A Save refused with errors, for those with no field to sit next to. */
    onError?: (errors: Record<string, string>) => void;
}

/**
 * The one Save of a record page with a single form (Categories, Units, Locations, Warehouses,
 * Groups): Save/Create with `useRecordSave`, the unsaved-changes guard and Ctrl/⌘+S. `submit` is
 * the form's `onSubmit`, so Enter in a field saves too.
 */
export function useOnePartSave<T extends Record<string, any>>(form: InertiaFormProps<T>, options: OnePartOptions<T>) {
    const { editable, createUrl, updateUrl, onSaved, onError } = options;

    const savePart = (): Promise<SaveResult> => {
        const request = onePartRequest(createUrl, updateUrl);
        if (request.method === 'post') {
            // What was saved is the new starting point, so leaving afterwards doesn't warn.
            return submitPart((visit) => form.post(request.url, visit), { onSuccess: () => form.setDefaults() });
        }
        // What was sent becomes the starting point.
        let sent = form.data;
        form.transform((data) => {
            sent = data;
            return data;
        });
        return submitPart((visit) => form.put(request.url, visit), {
            preserveScroll: request.preserveScroll,
            onSuccess: () => {
                form.setDefaults(sent);
                onSaved?.(sent);
            },
            onError,
        });
    };

    const record = useRecordSave([{ form, editable, always: updateUrl === null, save: savePart }]);
    const save = () => void record.save();
    useUnsavedChanges(record.dirty);
    useSaveShortcut(save, record.dirty && !record.running);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    return { record, save, submit };
}
