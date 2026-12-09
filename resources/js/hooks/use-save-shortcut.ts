import { useEffect, useEffectEvent } from 'react';

import { isSaveKey, isSaveShortcut } from '@/lib/record-save';

/** Something modal is open (the "every company" confirm, ⌘K, the image): Ctrl/⌘+S is not for the page then. */
function dialogOpen() {
    return document.querySelector('[role="dialog"], [role="alertdialog"]') !== null;
}

/**
 * Ctrl/⌘+S on a record page runs `onSave` when `enabled` (something changed, nothing running). It
 * listens in the capture phase so it works from inside inputs, and always stops the browser's
 * own save dialog on the page, even when it does nothing.
 */
export function useSaveShortcut(onSave: () => void, enabled: boolean) {
    const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
        if (!isSaveKey(event)) return;
        event.preventDefault();
        if (isSaveShortcut(event) && enabled && !dialogOpen()) {
            onSave();
        }
    });

    useEffect(() => {
        const listener = (event: KeyboardEvent) => onKeyDown(event);
        window.addEventListener('keydown', listener, { capture: true });

        return () => window.removeEventListener('keydown', listener, { capture: true });
    }, []);
}
