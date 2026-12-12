import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import { listenForLeaving } from '@/hooks/use-unsaved-changes';
import { logAppVersion } from '@/lib/app-version';
import { listenForFlashToasts } from '@/lib/flash';

if (typeof window !== 'undefined') {
    listenForFlashToasts();
    listenForLeaving();
    logAppVersion();
}

void createInertiaApp({
    serverHead: true,
    progress: {
        color: 'var(--primary)',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
