import inertia from '@inertiajs/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { readFileSync } from 'node:fs';
import { defineConfig, lazyPlugins } from 'vite-plus';

/** `version` from Cargo.toml's `[package]` section, the app's one version number. */
function cargoVersion(): string {
    const cargo = readFileSync(new URL('./Cargo.toml', import.meta.url), 'utf8');
    const version = /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1];
    if (!version) {
        throw new Error('Cargo.toml has no [package] version');
    }

    return version;
}

export default defineConfig({
    define: {
        __APP_VERSION__: JSON.stringify(cargoVersion()),
        __APP_BUILT_AT__: JSON.stringify(new Date().toISOString()),
    },
    lint: {
        ignorePatterns: ['public/**', 'bootstrap/ssr/**', 'storage/**', 'target/**', '.agents/**', '.claude/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: ['**/*.md', 'resources/views/**', '.agents/**', '.claude/**'],
    },
    test: {
        include: ['resources/js/**/*.test.{ts,tsx}'],
    },
    plugins: lazyPlugins(() => [
        // Unit tests don't need it, and it refuses to start a dev server when CI=true.
        ...(process.env.VITEST
            ? []
            : [
                  laravel({
                      input: 'resources/js/app.tsx',
                      refresh: ['resources/views/**'],
                      // The Rust server uses HTTP by default.
                      detectTls: false,
                  }),
              ]),
        inertia(),
        react(),
        tailwindcss(),
    ]),
    server: {
        host: 'localhost',
        // The app writes to storage/ and Cargo to target/: neither is a change to the frontend.
        watch: { ignored: ['**/storage/**', '**/target/**'] },
    },
});
