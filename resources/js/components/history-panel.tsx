import { Deferred } from '@inertiajs/react';
import { ArrowRightIcon } from 'lucide-react';

import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { describe, formatDate, formatDateTime, HISTORY_LIMIT, initials, timeAgo } from '@/lib/history';
import type { FieldChange, HistoryEntry } from '@/types';

interface Props {
    /** The deferred `history` prop of the page, newest first. */
    history?: HistoryEntry[];
    /** The company's timezone, so entries group by its days. */
    timeZone: string;
}

/** Odoo-style history of a record: who created it, who changed what, and when. */
export function HistoryPanel({ history, timeZone }: Props) {
    return (
        <Card>
            <CardHeader>
                <CardTitle>History</CardTitle>
                <Deferred data="history" fallback={<Skeleton className="h-4 w-48" />} rescue={null}>
                    <Summary history={history ?? []} timeZone={timeZone} />
                </Deferred>
            </CardHeader>
            <CardContent>
                <Deferred data="history" fallback={<Loading />} rescue={<Failed />}>
                    <Timeline history={history ?? []} timeZone={timeZone} />
                </Deferred>
            </CardContent>
        </Card>
    );
}

function Summary({ history, timeZone }: { history: HistoryEntry[]; timeZone: string }) {
    const created = history.find((entry) => entry.event === 'created');
    const latest = history.find((entry) => entry.event !== 'created');

    if (!created && !latest) {
        return null;
    }

    return (
        <CardDescription className="flex flex-wrap gap-x-3">
            {created && (
                <span>
                    Created by {created.userName} · {formatDate(created.createdAt, timeZone)}
                </span>
            )}
            {latest && (
                <span>
                    Last changed by {latest.userName} · {timeAgo(latest.createdAt)}
                </span>
            )}
        </CardDescription>
    );
}

function Timeline({ history, timeZone }: { history: HistoryEntry[]; timeZone: string }) {
    if (history.length === 0) {
        return <p className="text-sm text-muted-foreground">No changes recorded yet.</p>;
    }

    const days = new Map<string, HistoryEntry[]>();
    for (const entry of history) {
        const day = formatDate(entry.createdAt, timeZone);
        days.set(day, [...(days.get(day) ?? []), entry]);
    }

    return (
        <div className="flex flex-col gap-6">
            {[...days].map(([day, entries]) => (
                <section key={day} className="flex flex-col gap-4">
                    <div className="flex items-center gap-3 text-xs text-muted-foreground">
                        <div className="h-px flex-1 bg-border" />
                        {day}
                        <div className="h-px flex-1 bg-border" />
                    </div>
                    {entries.map((entry) => (
                        <EntryRow key={entry.id} entry={entry} timeZone={timeZone} />
                    ))}
                </section>
            ))}
            {history.length >= HISTORY_LIMIT && (
                <p className="text-center text-xs text-muted-foreground">
                    Showing the latest {HISTORY_LIMIT} changes. Older ones are in Admin → Audit log.
                </p>
            )}
        </div>
    );
}

export function EntryRow({
    entry,
    timeZone,
    showRecord = false,
    madeIn = null,
}: {
    entry: HistoryEntry;
    timeZone: string;
    showRecord?: boolean;
    /** The company the change was made in, shown after the person's name when it isn't this one. */
    madeIn?: string | null;
}) {
    return (
        <div className="flex gap-3">
            <Avatar className="size-8">
                <AvatarFallback className="text-xs">{initials(entry.userName)}</AvatarFallback>
            </Avatar>
            <div className="flex min-w-0 flex-1 flex-col gap-1 text-sm">
                <div className="flex flex-wrap items-baseline gap-x-2">
                    <span className="font-medium">{entry.userName}</span>
                    {madeIn && <span className="text-muted-foreground">in {madeIn}</span>}
                    <span className="text-muted-foreground">{describe(entry, showRecord)}</span>
                    <span className="text-xs text-muted-foreground" title={formatDateTime(entry.createdAt, timeZone)}>
                        {timeAgo(entry.createdAt)}
                    </span>
                </div>
                {entry.changes.length > 0 && (
                    <ul className="flex flex-col gap-0.5">
                        {entry.changes.map((change) => (
                            <ChangeLine key={change.field} change={change} />
                        ))}
                    </ul>
                )}
            </div>
        </div>
    );
}

function ChangeLine({ change }: { change: FieldChange }) {
    return (
        <li className="flex flex-wrap items-center gap-1.5 text-muted-foreground">
            <span>{change.field}:</span>
            {change.old !== null && (
                <>
                    <span className="line-through decoration-muted-foreground/50">{change.old}</span>
                    <ArrowRightIcon className="size-3" aria-label="to" />
                </>
            )}
            <span className="text-foreground">{change.new ?? '—'}</span>
        </li>
    );
}

function Failed() {
    return <p className="text-sm text-destructive">The history couldn't be loaded. Reload the page to try again.</p>;
}

function Loading() {
    return (
        <div className="flex flex-col gap-4">
            {[0, 1, 2].map((key) => (
                <div key={key} className="flex gap-3">
                    <Skeleton className="size-8 rounded-full" />
                    <div className="flex flex-1 flex-col gap-2">
                        <Skeleton className="h-4 w-1/3" />
                        <Skeleton className="h-4 w-2/3" />
                    </div>
                </div>
            ))}
        </div>
    );
}
