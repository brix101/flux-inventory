import { Link, router, usePage } from '@inertiajs/react';
import { BellIcon } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from '@/components/ui/popover';
import { Spinner } from '@/components/ui/spinner';
import { useCurrentCompany } from '@/hooks/use-company';
import { formatDateTime, timeAgo } from '@/lib/history';
import { badgeCount, notificationText, openNotificationUrl } from '@/lib/notifications';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';
import type { NotificationLine } from '@/types/notes';

const REFRESH_MS = 60_000;

class HttpFailure extends Error {
    constructor(
        url: string,
        readonly status: number,
    ) {
        super(`${url} failed with ${status}`);
    }
}

/** Fetches JSON from a company endpoint; a signed-out user gets a 401 instead of the login page. */
async function getJson<T>(url: string, signal: AbortSignal): Promise<T> {
    const response = await fetch(url, {
        headers: { Accept: 'application/json' },
        credentials: 'same-origin',
        signal,
    });
    if (!response.ok) {
        throw new HttpFailure(url, response.status);
    }
    return (await response.json()) as T;
}

interface Latest {
    lines: NotificationLine[];
    loading: boolean;
    failed: boolean;
}

/**
 * The top bar's bell: the unread count across every company the user belongs to (the shared
 * `unreadNotifications` prop, refreshed every minute while the tab is visible and on focus), and
 * the latest 20 lines when opened. Opening a line marks it read and goes to its record in its own
 * company.
 */
export function NotificationBell() {
    const { props, component } = usePage<SharedProps>();
    const company = useCurrentCompany();
    const code = company?.code;
    const [count, setCount] = useState(props.unreadNotifications ?? 0);
    const [open, setOpen] = useState(false);
    const [latest, setLatest] = useState<Latest>({ lines: [], loading: false, failed: false });
    const [markingAll, setMarkingAll] = useState(false);
    // The count poll in flight, so Mark all read can drop an answer counted before it.
    const poll = useRef<AbortController | null>(null);

    // Every page response brings the current count (partial reloads keep the last one).
    useEffect(
        () =>
            router.on('success', (event) => {
                const unread = event.detail.page.props.unreadNotifications;
                if (typeof unread === 'number') {
                    setCount(unread);
                }
            }),
        [],
    );

    useEffect(() => {
        if (!code) {
            return;
        }
        let stopped = false;
        const refresh = async () => {
            if (stopped || document.visibilityState !== 'visible') {
                return;
            }
            poll.current?.abort();
            const controller = new AbortController();
            poll.current = controller;
            try {
                const answer = await getJson<{ count: number }>(`/${code}/notifications/count`, controller.signal);
                if (!controller.signal.aborted) {
                    setCount(answer.count);
                }
            } catch (error) {
                // Signed out: stop asking. Anything else keeps the last count; the next minute tries again.
                if (error instanceof HttpFailure && error.status === 401) {
                    stop();
                }
            }
        };
        const onVisibilityChange = () => void refresh();
        const onFocus = () => void refresh();
        const timer = window.setInterval(() => void refresh(), REFRESH_MS);
        document.addEventListener('visibilitychange', onVisibilityChange);
        window.addEventListener('focus', onFocus);
        function stop() {
            stopped = true;
            window.clearInterval(timer);
            document.removeEventListener('visibilitychange', onVisibilityChange);
            window.removeEventListener('focus', onFocus);
            poll.current?.abort();
        }

        return stop;
    }, [code]);

    useEffect(() => {
        if (!open || !code) {
            return;
        }
        const controller = new AbortController();
        setLatest((current) => ({ ...current, loading: true, failed: false }));
        void (async () => {
            try {
                const lines = await getJson<NotificationLine[]>(`/${code}/notifications/latest`, controller.signal);
                setLatest({ lines, loading: false, failed: false });
            } catch {
                if (!controller.signal.aborted) {
                    setLatest((current) => ({ ...current, loading: false, failed: true }));
                }
            }
        })();

        return () => controller.abort();
    }, [open, code]);

    if (!company || !code) {
        return null;
    }

    const markAllRead = () => {
        setMarkingAll(true);
        poll.current?.abort();
        let failed = false;
        // Async and partial: it never cancels a save in progress on the page, and only the count reloads
        // (See all reloads its lines too).
        router.post(
            `/${code}/notifications/read-all`,
            {},
            {
                async: true,
                preserveScroll: true,
                preserveState: true,
                only: component === 'notifications/Index' ? [] : ['unreadNotifications'],
                onHttpException: () => {
                    failed = true;
                },
                onSuccess: () => {
                    // A refused request still ends here, after its error page.
                    if (failed) {
                        return;
                    }
                    const now = new Date().toISOString();
                    setCount(0);
                    setLatest((current) => ({
                        ...current,
                        lines: current.lines.map((line) => ({ ...line, readAt: line.readAt ?? now })),
                    }));
                },
                onFinish: () => setMarkingAll(false),
            },
        );
    };

    const label = count === 0 ? 'Notifications' : `Notifications, ${count} unread`;

    return (
        <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger
                render={<Button variant="ghost" size="icon" className="relative" aria-label={label} title={label} />}
            >
                <BellIcon />
                {count > 0 && (
                    <span
                        aria-hidden="true"
                        className="absolute -top-0.5 -right-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[11px] leading-none font-medium text-primary-foreground tabular-nums"
                    >
                        {badgeCount(count)}
                    </span>
                )}
            </PopoverTrigger>
            <PopoverContent align="end" className="w-[min(24rem,calc(100vw-1rem))] gap-0 p-0">
                <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
                    <PopoverTitle>Notifications</PopoverTitle>
                    <Button variant="ghost" size="sm" disabled={count === 0 || markingAll} onClick={markAllRead}>
                        Mark all read
                    </Button>
                </div>
                <div className="max-h-[min(28rem,70vh)] overflow-y-auto">
                    {latest.loading && latest.lines.length === 0 ? (
                        <div className="flex justify-center p-6">
                            <Spinner />
                        </div>
                    ) : latest.failed ? (
                        <p className="p-4 text-center text-muted-foreground">Couldn't load notifications</p>
                    ) : latest.lines.length === 0 ? (
                        <p className="p-4 text-center text-muted-foreground">No notifications yet</p>
                    ) : (
                        <ul className="divide-y">
                            {latest.lines.map((line) => (
                                <li key={line.id}>
                                    <BellLine line={line} companyCode={code} onOpen={() => setOpen(false)} />
                                </li>
                            ))}
                        </ul>
                    )}
                </div>
                <div className="border-t p-1">
                    <Button
                        variant="ghost"
                        size="sm"
                        className="w-full"
                        nativeButton={false}
                        render={<Link href={`/${code}/notifications`} onClick={() => setOpen(false)} />}
                    >
                        See all
                    </Button>
                </div>
            </PopoverContent>
        </Popover>
    );
}

function BellLine({ line, companyCode, onOpen }: { line: NotificationLine; companyCode: string; onOpen: () => void }) {
    const { sentence, detail } = notificationText(line);
    const unread = line.readAt === null;

    return (
        <Link
            href={openNotificationUrl(companyCode, line.id)}
            onClick={onOpen}
            className="flex gap-2 px-3 py-2.5 outline-none hover:bg-muted focus-visible:bg-muted"
        >
            <span
                aria-hidden="true"
                className={cn('mt-1.5 size-2 shrink-0 rounded-full', unread ? 'bg-primary' : 'bg-transparent')}
            />
            <span className="grid min-w-0 gap-0.5">
                <span className={cn('line-clamp-2 break-words', unread && 'font-medium')}>
                    {unread && <span className="sr-only">Unread: </span>}
                    {sentence}
                </span>
                {detail && <span className="line-clamp-1 text-muted-foreground">{detail}</span>}
                <span className="text-xs text-muted-foreground">
                    {line.company.name} ·{' '}
                    <time dateTime={line.createdAt} title={formatDateTime(line.createdAt)}>
                        {timeAgo(line.createdAt)}
                    </time>
                </span>
            </span>
        </Link>
    );
}
