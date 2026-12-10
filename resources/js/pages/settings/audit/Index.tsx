import { HistoryIcon } from 'lucide-react';
import { useCallback } from 'react';

import { EmptyState } from '@/components/empty-state';
import { EntryRow } from '@/components/history-panel';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { Pagination } from '@/components/list/pagination';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import { countEntries, eventLabels, recordLabels } from '@/lib/history';
import { visitList } from '@/lib/list-query';
import type { Company, HistoryEntry } from '@/types';
import type { CursorPage, FilterDefinition, ListQuery } from '@/types/list';

type Filters = {
    user: number | null;
    event: string | null;
    record_type: string | null;
    from: string | null;
    to: string | null;
};

/** `madeIn` names the company an edit was made in, when it isn't this one (a product this company owns). */
type AuditRow = HistoryEntry & { madeIn: string | null };

interface Props {
    company: Company;
    entries: CursorPage<AuditRow>;
    filters: Filters;
    users: { value: string; label: string }[];
    events: string[];
    recordTypes: string[];
}

export default function AuditLog({ company, entries, filters, users, events, recordTypes }: Props) {
    const path = `/${company.code}/settings/audit`;
    const change = useCallback((changes: ListQuery) => visitList(path, { ...filters }, changes), [path, filters]);
    const filterDefinitions: FilterDefinition[] = [
        { type: 'select', key: 'user', label: 'User', options: users },
        {
            type: 'select',
            key: 'event',
            label: 'Event',
            options: events.map((event) => ({ value: event, label: eventLabels[event] ?? event })),
        },
        {
            type: 'select',
            key: 'record_type',
            label: 'Record',
            options: recordTypes.map((type) => ({ value: type, label: recordLabels[type] ?? type })),
        },
        { type: 'date-range', key: 'date', label: 'Date', fromKey: 'from', toKey: 'to' },
    ];
    const filtering = Object.values(filters).some((value) => value !== null && value !== '');

    return (
        <ListPage
            title="Audit log"
            description="Every change in this company, and other companies' edits to products it owns, newest first. Entries can't be edited."
            action={<ExportButton path={path} filters={filters} />}
        >
            <ListToolbar query={filters} onChange={change} filters={filterDefinitions} />

            {entries.data.length === 0 ? (
                <div className="rounded-lg border py-8">
                    <EmptyState
                        icon={HistoryIcon}
                        title={filtering ? 'No entries match these filters' : 'No entries yet'}
                        action={
                            filtering && (
                                <Button
                                    variant="outline"
                                    onClick={() =>
                                        change({ user: null, event: null, record_type: null, from: null, to: null })
                                    }
                                >
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                </div>
            ) : (
                <Card>
                    <CardContent className="flex flex-col gap-5">
                        <p className="text-sm text-muted-foreground">
                            {countEntries(entries.data.length)} on this page
                        </p>
                        {entries.data.map((entry) => (
                            <EntryRow
                                key={entry.id}
                                entry={entry}
                                timeZone={company.timezone}
                                showRecord
                                madeIn={entry.madeIn}
                            />
                        ))}
                    </CardContent>
                </Card>
            )}

            <Pagination prev={entries.prev_page_url} next={entries.next_page_url} label="Newest first" />
        </ListPage>
    );
}
