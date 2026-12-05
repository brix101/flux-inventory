import { router } from '@inertiajs/react';
import { useEffect } from 'react';

const message = 'You have unsaved changes. Leave this page and lose them?';

/**
 * Warns before leaving a form with unsaved changes: Inertia visits to another page ask first, and
 * closing or reloading the tab gets the browser's own prompt. Submitting the form, partial reloads
 * and prefetches are not leaving, so they go through.
 */
export function useUnsavedChanges(isDirty: boolean) {
    useEffect(() => {
        if (!isDirty) {
            return;
        }

        const removeBefore = router.on('before', (event) => {
            const visit = event.detail.visit;
            const partialReload = visit.only.length > 0 || visit.except.length > 0;
            const leaving = visit.method === 'get' && !visit.prefetch && !visit.async && !partialReload;

            if (leaving && !window.confirm(message)) {
                event.preventDefault();
            }
        });

        const onBeforeUnload = (event: BeforeUnloadEvent) => {
            event.preventDefault();
        };
        window.addEventListener('beforeunload', onBeforeUnload);

        return () => {
            removeBefore();
            window.removeEventListener('beforeunload', onBeforeUnload);
        };
    }, [isDirty]);
}
