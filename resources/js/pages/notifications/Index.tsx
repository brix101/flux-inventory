import { router, usePage } from '@inertiajs/react';
import { BellIcon } from 'lucide-react';
import { useCallback, useState } from 'react';

import { EmptyState } from '@/components/empty-state';
import { DataTable } from '@/components/list/data-table';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { formatDateTime, timeAgo } from '@/lib/history';
import { visitList } from '@/lib/list-query';
import { notificationText, openNotificationUrl } from '@/lib/notifications';
import { cn } from '@/lib/utils';
import type { Company, SharedProps } from '@/types';
import type { Column, FilterDefinition, ListQuery, NumberedPage } from '@/types/list';
import type { NotificationLine } from '@/types/notes';

type Filters = {
    company: string | number | null;
    /** `unread`, or empty for every notification. */
    show: string | null;
    per_page: number | null;
};

interface CompanyOption {
    id: number;
    name: string;
    code: string;
}

interface Props {
    company: Company;
    notifications: NumberedPage<NotificationLine>;
    /** The user's active companies, for the company filter. */
    companies: CompanyOption[];
    filters: Filters;
}

/** See all: the user's notifications from every company they belong to, newest first. */
export default function NotificationsIndex({ company, notifications, companies, filters }: Props) {
    const unread = usePage<SharedProps>().props.unreadNotifications ?? 0;
    const path = `/${company.code}/notifications`;
    const [marking, setMarking] = useState<number | 'all' | null>(null);
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: notifications.current_page }, changes),
        [path, filters, notifications.current_page],
    );
    const unreadOnly = filters.show === 'unread';
    // A page past the last one (an old link, or lines marked read meanwhile) has none, though others do.
    const pastTheEnd = notifications.data.length === 0 && notifications.total > 0;

    const mark = (target: number | 'all') => {
        setMarking(target);
        router.post(
            target === 'all' ? `${path}/read-all` : `${path}/${target}/read`,
            {},
            {
                preserveScroll: true,
                preserveState: true,
                // Marking the last unread line of a later page leaves it empty: show the page before.
                onSuccess: (page) => {
                    const lines = page.props.notifications as NumberedPage<NotificationLine> | undefined;
                    if (lines && lines.data.length === 0 && lines.prev_page_url) {
                        router.visit(lines.prev_page_url, { preserveScroll: true });
                    }
                },
                onFinish: () => setMarking(null),
            },
        );
    };

    const columns: Column<NotificationLine>[] = [
        {
            key: 'notification',
            label: 'Notification',
            link: true,
            fixed: true,
            cell: (line) => {
                const { sentence, detail } = notificationText(line);
                const isUnread = line.readAt === null;
                // A minimum width: on a phone the table scrolls sideways instead of wrapping a word per line.
                return (
                    <span className="flex max-w-xl min-w-56 gap-2 whitespace-normal">
                        <span
                            aria-hidden="true"
                            className={cn(
                                'mt-1.5 size-2 shrink-0 rounded-full',
                                isUnread ? 'bg-primary' : 'bg-transparent',
                            )}
                        />
                        <span className="grid gap-0.5">
                            <span className={cn('line-clamp-3 break-words', isUnread && 'font-medium')}>
                                {isUnread && <span className="sr-only">Unread: </span>}
                                {sentence}
                            </span>
                            {detail && <span className="line-clamp-2 text-muted-foreground">{detail}</span>}
                        </span>
                    </span>
                );
            },
        },
        {
            key: 'company',
            label: 'Company',
            cell: (line) => line.company.name,
        },
        {
            key: 'when',
            label: 'When',
            cell: (line) => (
                <time dateTime={line.createdAt} title={formatDateTime(line.createdAt)}>
                    {timeAgo(line.createdAt)}
                </time>
            ),
        },
        {
            key: 'actions',
            label: '',
            className: 'text-right',
            cell: (line) =>
                line.readAt === null && (
                    <Button
                        variant="ghost"
                        size="sm"
                        disabled={marking !== null}
                        aria-label={`Mark read: ${notificationText(line).sentence}`}
                        onClick={() => mark(line.id)}
                    >
                        Mark read
                    </Button>
                ),
        },
    ];
    const filterDefinitions: FilterDefinition[] = [
        {
            type: 'select',
            key: 'company',
            label: 'Company',
            options: companies.map((option) => ({ value: String(option.id), label: option.name })),
        },
    ];
    const filtering = Boolean(filters.company || unreadOnly);

    return (
        <ListPage
            title="Notifications"
            description="Mentions and requests to check a record, from every company you belong to."
            action={
                <Button variant="outline" disabled={unread === 0 || marking !== null} onClick={() => mark('all')}>
                    Mark all read
                </Button>
            }
        >
            <div className="flex flex-wrap items-center gap-2">
                <div role="group" aria-label="Show" className="inline-flex rounded-lg border p-0.5">
                    {(
                        [
                            [null, 'All'],
                            ['unread', 'Unread'],
                        ] as const
                    ).map(([value, text]) => {
                        const active = (filters.show === 'unread' ? 'unread' : null) === value;
                        return (
                            <Button
                                key={text}
                                variant={active ? 'secondary' : 'ghost'}
                                size="sm"
                                aria-pressed={active}
                                onClick={() => change({ show: value })}
                            >
                                {text}
                            </Button>
                        );
                    })}
                </div>
                <ListToolbar query={filters} onChange={change} filters={filterDefinitions} />
            </div>

            <DataTable
                name="notifications"
                rows={notifications.data}
                columns={columns}
                href={(line) => openNotificationUrl(company.code, line.id)}
                empty={
                    pastTheEnd ? (
                        <EmptyState
                            icon={BellIcon}
                            title="This page is empty"
                            description="There are fewer notifications than when it was opened."
                            action={
                                <Button variant="outline" onClick={() => change({ page: 1 })}>
                                    Go to page 1
                                </Button>
                            }
                        />
                    ) : (
                        <EmptyState
                            icon={BellIcon}
                            title={
                                filtering
                                    ? unreadOnly && !filters.company
                                        ? 'No unread notifications'
                                        : 'No notification matches these filters'
                                    : 'No notifications yet'
                            }
                            description={
                                filtering
                                    ? undefined
                                    : 'You get one when someone mentions you or asks you to check a record.'
                            }
                            action={
                                filtering && (
                                    <Button variant="outline" onClick={() => change({ company: null, show: null })}>
                                        Clear filters
                                    </Button>
                                )
                            }
                        />
                    )
                }
            />

            <PageNumbers page={notifications} onPerPage={(perPage) => change({ per_page: perPage })} />
        </ListPage>
    );
}
