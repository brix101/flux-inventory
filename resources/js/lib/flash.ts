import { router } from '@inertiajs/react';
import { toast } from 'sonner';

export interface FlashToast {
    kind: 'success' | 'error';
    message: string;
}

/** The toasts for a page's flash data: `toast` is a success, `error` an error; anything else is ignored. */
export function flashToasts(flash: Record<string, unknown> | null | undefined): FlashToast[] {
    const toasts: FlashToast[] = [];

    if (typeof flash?.toast === 'string' && flash.toast !== '') {
        toasts.push({ kind: 'success', message: flash.toast });
    }
    if (typeof flash?.error === 'string' && flash.error !== '') {
        toasts.push({ kind: 'error', message: flash.error });
    }

    return toasts;
}

/**
 * Shows the server's flash messages as toasts. Inertia's `flash` event fires once per real visit
 * (and on the first page load), never for deferred-prop loads, so a save toasts once even on pages
 * that defer their History. Registered once, before the app renders, so the first page's flash
 * isn't missed; sonner keeps toasts until its `Toaster` mounts.
 */
export function listenForFlashToasts(): () => void {
    return router.on('flash', (event) => {
        for (const { kind, message } of flashToasts(event.detail.flash)) {
            toast[kind](message);
        }
    });
}
