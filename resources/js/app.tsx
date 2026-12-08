import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import { logAppVersion } from '@/lib/app-version';
import { listenForFlashToasts } from '@/lib/flash';

if (typeof window !== 'undefined') {
    listenForFlashToasts();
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
