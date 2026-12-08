import { describe, expect, it } from 'vite-plus/test';

import { formatBuiltAt, serverVersion, versionBanner, versionMismatch } from './app-version';

const builtAt = new Date(2026, 11, 8, 1, 58, 30).toISOString();
const build = { version: '0.7.0', builtAt };

describe('formatBuiltAt', () => {
    it('shows the build time to the minute in local time', () => {
        expect(formatBuiltAt(builtAt)).toBe('2026-12-08 01:58');
    });

    it('keeps text that is not a date', () => {
        expect(formatBuiltAt('soon')).toBe('soon');
    });
});

describe('versionBanner', () => {
    it('names the version and build time', () => {
        expect(versionBanner(build)).toBe('Flux 0.7.0 · built 2026-12-08 01:58');
    });
});

describe('versionMismatch', () => {
    it('is quiet when the versions match', () => {
        expect(versionMismatch(build, { version: '0.7.0' })).toBeNull();
    });

    it('warns when the server runs another version', () => {
        expect(versionMismatch(build, { version: '0.8.0' })).toBe(
            'Flux: the server is running 0.8.0, this tab 0.7.0. Reload to update.',
        );
    });
});

describe('serverVersion', () => {
    it('reads the shared app prop', () => {
        expect(serverVersion({ app: { version: '0.7.0' } })).toEqual({ version: '0.7.0' });
    });

    it('is null when the prop is missing or malformed', () => {
        expect(serverVersion({})).toBeNull();
        expect(serverVersion({ app: null })).toBeNull();
        expect(serverVersion({ app: { version: 7 } })).toBeNull();
    });
});
