import type { HistoryEntry } from '@/types';

const named: Record<string, string> = {
    'user.access_changed': 'changed access rights',
    'user.joined': 'added to the company',
    'group.changed': 'changed',
};

const recordNames: Record<string, string> = {
    company: 'company',
    group: 'group',
    invitation: 'invitation',
    user: 'user',
};

/** "created the group Sales: Manager", "changed access rights", ... */
export function describe(entry: HistoryEntry, showRecord = true): string {
    const record = showRecord ? ` ${recordNames[entry.recordType] ?? entry.recordType} ${entry.recordLabel}` : '';

    switch (entry.event) {
        case 'created':
            return `created${record}`;
        case 'updated':
            return `changed${record}`;
        case 'deleted':
            return `deleted${record}`;
        default:
            return `${named[entry.event] ?? entry.event}${record}`;
    }
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });
const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['week', 604_800],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
];

export function timeAgo(iso: string): string {
    const seconds = (new Date(iso).getTime() - Date.now()) / 1000;
    for (const [unit, size] of units) {
        if (Math.abs(seconds) >= size) {
            return relative.format(Math.round(seconds / size), unit);
        }
    }
    return 'just now';
}

export function formatDate(iso: string): string {
    return new Date(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
}

export function formatDateTime(iso: string): string {
    return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

export function initials(name: string): string {
    return name
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 2)
        .map((part) => part[0]?.toUpperCase())
        .join('');
}
