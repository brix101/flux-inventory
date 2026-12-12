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

interface RecordSaveOptions {
    /** After every Save, however it ended (a tabbed page opens the tab with errors). */
    afterSave?: () => void;
    /** Another step is running (a PO approval step): Save waits, so the leave dialog offers none. */
    waiting?: boolean;
}

/**
 * The one Save of a record page: the changed parts the user may edit, the shared one first, each
 * request after the previous one finished (Inertia would cancel a visit still running). `running`
 * covers the "every company" confirm and the gap between the two requests, not only a request;
 * pages turn their cards and header buttons off while it's true. It guards the page against
 * leaving with unsaved changes, and the leave dialog's Save runs this same Save.
 */
export function useRecordSave(parts: RecordPart[], options: RecordSaveOptions = {}) {
    const running = useRef<Promise<SaveResult> | null>(null);
    const [busy, setBusy] = useState(false);
    const dirty = parts.some((part) => part.editable && part.form.isDirty);

    const run = async (steps: RecordPart[]): Promise<SaveResult> => {
        // The cards are off while saving, which takes the focus from the field ⌘S was pressed in.
        const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
        setBusy(true);
        try {
            return await runInOrder(steps.map((step) => step.save));
        } finally {
            running.current = null;
            setBusy(false);
            options.afterSave?.();
            // After React re-enables the cards.
            setTimeout(() => {
                const lost = document.activeElement === null || document.activeElement === document.body;
                if (lost && focused?.isConnected) focused.focus();
            });
        }
    };

    const save = (): Promise<SaveResult> => {
        if (running.current) return Promise.resolve('cancelled');
        const steps = saveSteps(parts.map((part) => ({ ...part, dirty: part.form.isDirty })));
        if (steps.length === 0) return Promise.resolve('saved');
        running.current = run(steps);
        return running.current;
    };

    /** Back to what was loaded or last saved, errors cleared, on every card. */
    const discard = () => parts.forEach((part) => part.form.resetAndClearErrors());

    useUnsavedChanges(dirty, {
        // A Save already running (the header's): the dialog waits for it instead of starting another.
        save: async () => (await (running.current ?? save())) === 'saved',
        discard,
        canSaveNow: !options.waiting,
    });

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
 * Groups): Save/Create with `useRecordSave` (which guards leaving) and Ctrl/⌘+S. `submit` is
 * the form's `onSubmit`, so Enter in a field saves too.
 */
export function useOnePartSave<T extends Record<string, any>>(form: InertiaFormProps<T>, options: OnePartOptions<T>) {
    const { editable, createUrl, updateUrl, onSaved, onError } = options;

    const savePart = (): Promise<SaveResult> => {
        const request = onePartRequest(createUrl, updateUrl);
        if (request.method === 'post') {
            // What was saved is the new starting point, so leaving afterwards doesn't warn.
            return submitPart((visit) => form.post(request.url, visit), { onSuccess: () => form.setDefaults() }, form);
        }
        // What was sent becomes the starting point.
        let sent = form.data;
        form.transform((data) => {
            sent = data;
            return data;
        });
        return submitPart(
            (visit) => form.put(request.url, visit),
            {
                preserveScroll: request.preserveScroll,
                onSuccess: () => {
                    form.setDefaults(sent);
                    onSaved?.(sent);
                },
                onError,
            },
            form,
        );
    };

    const record = useRecordSave([{ form, editable, always: updateUrl === null, save: savePart }]);
    const save = () => void record.save();
    useSaveShortcut(save, record.dirty && !record.running);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    return { record, save, submit };
}
