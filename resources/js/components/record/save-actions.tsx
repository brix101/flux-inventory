import { useEffect, useState } from 'react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';

interface Props {
    /** A new record: one Create button instead of Save and Discard. */
    isNew: boolean;
    /** Some card the user may edit has changes. */
    dirty: boolean;
    running: boolean;
    /** Another step on the page runs (an approval step, Cancel): both buttons wait, without the spinner. */
    waiting?: boolean;
    onSave: () => void;
    onDiscard: () => void;
}

/** The record header's Save and Discard (Create on a new record), for `useRecordSave`. */
export function SaveActions({ isNew, dirty, running, waiting = false, onSave, onDiscard }: Props) {
    const shortcut = useShortcutLabel();
    const label = isNew ? 'Create' : 'Save';

    return (
        <>
            {!isNew && dirty && (
                <Button type="button" variant="ghost" disabled={running || waiting} onClick={onDiscard}>
                    Discard
                </Button>
            )}
            <Button
                type="button"
                disabled={running || waiting || (!isNew && !dirty)}
                aria-busy={running}
                aria-keyshortcuts="Control+S Meta+S"
                title={`${label} (${shortcut})`}
                onClick={onSave}
            >
                {running && <Spinner aria-hidden="true" data-icon="inline-start" />}
                {label}
                {running && <span className="sr-only"> (saving…)</span>}
            </Button>
        </>
    );
}

/** "⌘S" on Apple devices, "Ctrl+S" elsewhere; read after mounting, so the server render matches. */
function useShortcutLabel() {
    const [label, setLabel] = useState('Ctrl+S');

    useEffect(() => {
        if (/Mac|iPhone|iPad/.test(navigator.platform)) {
            setLabel('⌘S');
        }
    }, []);

    return label;
}

/** Marks a record card whose form differs from what was loaded or last saved. */
export function UnsavedBadge({ show }: { show: boolean }) {
    return show ? <Badge variant="secondary">Unsaved changes</Badge> : null;
}

/**
 * A hidden submit button for a record card's form: pressing Enter in a field runs the page's one
 * Save, as it did when each card had its own button (browsers ignore Enter in a form with several
 * fields and no submit button). Inside the card's fieldset, so it's off while the card is.
 */
export function EnterSubmits() {
    return <button type="submit" className="sr-only" tabIndex={-1} aria-hidden="true" />;
}
