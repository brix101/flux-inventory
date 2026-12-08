import type { FluxVersions } from '@/lib/app-version';

declare global {
    /** `version` from Cargo.toml's `[package]`, read when Vite built this bundle. */
    const __APP_VERSION__: string;
    /** When Vite built this bundle (ISO 8601). */
    const __APP_BUILT_AT__: string;

    interface Window {
        /** Versions of this tab's bundle and of the server, for debugging from the console. */
        flux?: FluxVersions;
    }
}

export {};
