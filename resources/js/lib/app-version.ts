import { router } from '@inertiajs/react';

import type { SharedApp } from '@/types';

/** The browser bundle's version, baked in by `vite.config.ts`. */
export interface BuildVersion {
    version: string;
    builtAt: string;
}

export interface FluxVersions extends BuildVersion {
    server: SharedApp | null;
}

/** `2026-12-08 01:58` in the browser's time zone, or the raw text when it isn't a date. */
export function formatBuiltAt(builtAt: string): string {
    const date = new Date(builtAt);
    if (Number.isNaN(date.getTime())) {
        return builtAt;
    }
    const pad = (value: number) => String(value).padStart(2, '0');

    return (
        `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ` +
        `${pad(date.getHours())}:${pad(date.getMinutes())}`
    );
}

/** `Flux 0.7.0 · built 2026-12-08 01:58` */
export function versionBanner(build: BuildVersion): string {
    return `Flux ${build.version} · built ${formatBuiltAt(build.builtAt)}`;
}

/** The warning when the server runs another version than this tab's bundle, or null when they match. */
export function versionMismatch(build: BuildVersion, server: SharedApp): string | null {
    if (server.version === build.version) {
        return null;
    }

    return `Flux: the server is running ${server.version}, this tab ${build.version}. Reload to update.`;
}

/** The shared `app` prop when it has the expected shape. */
export function serverVersion(props: Record<string, unknown>): SharedApp | null {
    const app = props.app as Partial<SharedApp> | null | undefined;

    return typeof app?.version === 'string' ? { version: app.version } : null;
}

/**
 * Logs this tab's version once, keeps `window.flux` current and warns once per mismatch when the
 * server runs another version. Inertia's `navigate` event also fires for the first page, so this is
 * registered before the app renders. Nothing shows on screen.
 */
export function logAppVersion(): () => void {
    const build: BuildVersion = { version: __APP_VERSION__, builtAt: __APP_BUILT_AT__ };
    const warned = new Set<string>();
    window.flux = { ...build, server: null };
    console.info(`%c${versionBanner(build)}`, 'color: #64748b; font-weight: 600');

    return router.on('navigate', (event) => {
        const server = serverVersion(event.detail.page.props);
        window.flux = { ...build, server };

        const warning = server ? versionMismatch(build, server) : null;
        if (warning && !warned.has(warning)) {
            warned.add(warning);
            console.warn(warning);
        }
    });
}
