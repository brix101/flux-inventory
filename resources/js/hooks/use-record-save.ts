import { useRef, useState } from 'react';

import { runInOrder, saveSteps, type SaveResult } from '@/lib/record-save';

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
