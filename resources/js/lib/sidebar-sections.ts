/** The localStorage key remembering whether an app's sidebar section is open. */
export function sectionStorageKey(appKey: string) {
    return `sidebar:open:${appKey}`;
}

/**
 * Whether a section starts open: the one holding the current page always does, so its highlighted
 * item is never hidden; any other is open unless the user closed it.
 */
export function sectionStartsOpen(stored: string | null, isCurrent: boolean) {
    return isCurrent || stored !== '0';
}

export function storedSection(appKey: string): string | null {
    if (typeof window === 'undefined') {
        return null;
    }
    try {
        return window.localStorage.getItem(sectionStorageKey(appKey));
    } catch {
        return null;
    }
}

export function rememberSection(appKey: string, open: boolean) {
    if (typeof window === 'undefined') {
        return;
    }
    try {
        window.localStorage.setItem(sectionStorageKey(appKey), open ? '1' : '0');
    } catch {
        // Storage can be full or blocked (private mode); the section just won't be remembered.
    }
}
